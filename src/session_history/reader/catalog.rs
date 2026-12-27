//! 历史索引只缓存标题、身份和对话的文件偏移。打开详情或搜索前始终重新核对原件。
use super::{Candidate, Entry, Index, Sources, TOOLS, collect, same_directory};
use crate::{model::Tool, session_history::transcript};
use sha1::{Digest, Sha1};
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufReader, Read, Seek},
    ops::Range,
    path::Path,
    time::SystemTime,
};

// 最多常驻约 32 MiB 的行偏移，超额会话仍可搜索，按需退回逐行扫描。
const OFFSET_BUDGET: usize = 2_000_000;

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

fn key(tool: Tool, path: &Path, native: Option<&str>) -> u64 {
    let mut hash = Sha1::new();
    hash.update(tool.command().as_bytes());
    hash.update([0]);
    hash.update(path.as_os_str().as_encoded_bytes());
    hash.update([0]);
    hash.update(native.unwrap_or_default().as_bytes());
    let mut id = [0; 8];
    id.copy_from_slice(&hash.finalize()[..8]);
    u64::from_le_bytes(id)
}

#[derive(Default)]
struct Messages {
    count: usize,
    title: String,
    has_user: bool,
    spans: Vec<Range<u64>>,
}

impl Messages {
    fn record(&mut self, user: bool, body: &str, range: Range<u64>, budget: usize) {
        if self.count == 0 || user && !self.has_user {
            self.title = body
                .chars()
                .take(100)
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
        }
        self.has_user |= user;
        self.count += 1;
        if self.count <= budget {
            self.spans.push(range);
        } else if !self.spans.is_empty() {
            self.spans = Vec::new();
        }
    }
}

fn decode(
    tool: Tool,
    line: &[u8],
    pair: Option<&mut transcript::EventPair>,
) -> serde_json::Result<Option<(bool, String, bool)>> {
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    serde_json::from_slice(line).map(|record| {
        transcript::dialogue(tool, &record).filter(|(user, body, fallback)| {
            !*fallback || !pair.is_some_and(|pair| pair.duplicate(&record, *user, body))
        })
    })
}

fn inspect(
    tool: Tool,
    root: &Path,
    mut file: Candidate,
    budget: usize,
    current: &impl Fn() -> bool,
) -> io::Result<Option<Entry>> {
    let mut reader = file.open()?;
    // 9P 不保证返回稳定的文件 ID，发行版内的记录只按大小和时间复核。
    file.file_id = if crate::wsl::unc(&file.path).is_some() {
        None
    } else {
        Some(crate::files::text_buffer::identity(&reader)?.0)
    };
    let head = file.header(&mut reader, tool, current)?;
    reader.rewind()?;
    let mut messages = Messages::default();
    let mut events = Messages::default();
    let mut pair = transcript::EventPair::default();
    let mut malformed = false;
    let limited = transcript::read_lines(&mut reader, current, |at, line| {
        match decode(tool, line, Some(&mut pair)) {
            Ok(Some((user, text, fallback))) => {
                // Codex 的 event_msg 通常重复 response_item，只有整个文件无正式消息时才采用。
                let range = at..at + line.len() as u64;
                if !fallback {
                    messages.record(user, &text, range, budget);
                } else if messages.count == 0 {
                    events.record(user, &text, range, budget);
                }
            }
            Err(_) => malformed = true,
            Ok(None) => {}
        }
        true
    })?;
    file.verify(&reader)?;
    let messages = if messages.count == 0 {
        events
    } else {
        messages
    };
    if messages.count == 0 && head.parent_id.is_none() && (!head.limited || head.cwd.is_none()) {
        if limited || malformed || head.limited {
            return Err(io::ErrorKind::InvalidData.into());
        }
        return Ok(None);
    }
    let native = head.identity.value();
    Ok(Some(Entry {
        adapter: None,
        id: key(tool, &file.path, native),
        tool,
        title: messages.title,
        when: String::new(),
        root: root.to_owned(),
        native_source: false,
        parent_id: head.parent_id,
        root_id: None,
        agent_count: 0,
        native_id: native.map(str::to_owned),
        cwd: head.cwd,
        message_count: messages.count,
        partial: limited || malformed,
        spans: messages.spans.into(),
        file,
    }))
}

// 按枚举顺序交付，保证同时间文件的顺序、首屏和偏移预算不随线程调度变化。
// 每个工作线程最多提前处理一份文件，线程不可用时由当前后台任务接手。
fn inspect_files(
    tool: Tool,
    root: &Path,
    jobs: &[(Candidate, Option<Entry>)],
    current: &(impl Fn() -> bool + Sync),
    mut visit: impl FnMut(io::Result<Option<Entry>>),
) {
    let lanes = if jobs.len() < 4 || crate::wsl::unc(root).is_some() {
        1
    } else {
        std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
    };
    let read = |(file, old): &(Candidate, Option<Entry>)| {
        if let Some(old) = old
            && old.file.open().is_ok()
        {
            return Ok(Some(old.clone()));
        }
        inspect(tool, root, file.clone(), OFFSET_BUDGET / lanes, current)
    };
    std::thread::scope(|scope| {
        let mut workers = Vec::new();
        for lane in 1..lanes {
            let (tx, rx) = std::sync::mpsc::sync_channel(0);
            let read = &read;
            let _ = std::thread::Builder::new().spawn_scoped(scope, move || {
                for job in jobs.iter().skip(lane).step_by(lanes) {
                    if !current() || tx.send(read(job)).is_err() {
                        break;
                    }
                }
            });
            workers.push(rx);
        }
        for (i, job) in jobs.iter().enumerate() {
            if !current() {
                break;
            }
            let item = match i % lanes {
                0 => read(job),
                lane => workers[lane - 1].recv().unwrap_or_else(|_| read(job)),
            };
            if !current() {
                break;
            }
            visit(item);
        }
    });
}

pub(in crate::session_history) fn catalog(
    sources: &Sources,
    project: Option<&Path>,
    previous: Index,
    current: impl Fn() -> bool + Sync,
    mut progress: impl FnMut(usize, usize, &[Entry]),
) -> Index {
    let mut result = Index::default();
    let mut extras = HashMap::<_, Vec<Entry>>::new();
    let mut previous: HashMap<_, _> = previous
        .entries
        .into_iter()
        .chain(previous.related)
        .filter_map(|entry| {
            if let Some(kind) = entry.adapter {
                extras.entry(kind).or_default().push(entry);
                None
            } else {
                Some(entry)
            }
        })
        .map(|entry| ((entry.tool.command(), entry.file.path.clone()), entry))
        .collect();
    let mut work = Vec::new();
    let mut total = 0;
    for (slot, tool) in TOOLS.into_iter().enumerate() {
        for root in sources.roots(tool) {
            let files = collect(&root.path, &mut result.stats[slot], &current);
            if !current() {
                return Index::default();
            }
            total += files.len();
            work.push((slot, tool, root, files));
        }
    }
    let zone = jiff::tz::TimeZone::system();
    let mut seen = HashSet::new();
    let mut budget = OFFSET_BUDGET;
    let mut done = 0;
    progress(done, total, &result.entries);
    for (slot, tool, root, files) in work {
        let stats = &mut result.stats[slot];
        let native_source = root.native;
        let root = root.path.as_path();
        let jobs: Vec<_> = files
            .into_iter()
            .map(|file| {
                let old = previous
                    .remove(&(tool.command(), file.path.clone()))
                    .filter(|old| {
                        old.root == root
                            && old.file.modified != SystemTime::UNIX_EPOCH
                            && old.file.modified == file.modified
                            && old.file.size == file.size
                    });
                (file, old)
            })
            .collect();
        inspect_files(tool, root, &jobs, &current, |item| {
            done += 1;
            progress(done, total, &result.entries);
            let mut item = match item {
                Ok(Some(item)) => item,
                Ok(None) => return,
                Err(_) => {
                    stats.skipped += 1;
                    return;
                }
            };
            if project.is_some_and(|p| !item.cwd.as_ref().is_some_and(|cwd| same_directory(cwd, p)))
            {
                return;
            }
            if !seen.insert(item.id) {
                stats.skipped += 1;
                return;
            }
            if item.spans.len() > budget {
                item.spans = Default::default();
            }
            budget -= item.spans.len();
            // 修改 CLI Home 或增删父项不能沿用旧的可续聊标志或子项数。
            item.native_source = native_source;
            item.root_id = None;
            item.agent_count = 0;
            item.when = jiff::Timestamp::try_from(item.file.modified)
                .map(|ts| {
                    ts.to_zoned(zone.clone())
                        .strftime("%Y-%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            stats.shown += 1;
            result.entries.push(item);
        });
        if !current() {
            return Index::default();
        }
    }
    if !current() {
        return Index::default();
    }
    for (i, kind) in super::super::adapters::Kind::ALL.into_iter().enumerate() {
        let Some(source) = sources.extra.get(&kind).filter(|v| v.enabled) else {
            continue;
        };
        if !current() {
            return Index::default();
        }
        let (entries, mut stats) = super::super::adapters::scan(
            kind,
            &source.path,
            extras.remove(&kind).unwrap_or_default(),
            &current,
        );
        let before = result.entries.len();
        result.entries.extend(entries.into_iter().filter(|entry| {
            project.is_none_or(|p| {
                entry
                    .cwd
                    .as_deref()
                    .is_some_and(|cwd| same_directory(cwd, p))
            }) && seen.insert(entry.id)
        }));
        stats.shown = result.entries.len() - before;
        result.stats[i + 2] = stats;
    }
    result
        .entries
        .sort_by_key(|item| std::cmp::Reverse(item.file.modified));
    group(&mut result);
    result
}

pub(super) fn group(index: &mut Index) {
    // 重复 ID 明确置为歧义。一次建表，每条父链最多 MAX_GENERATIONS 次查找。
    let mut lookup = HashMap::new();
    for (i, entry) in index.entries.iter().enumerate() {
        if entry.tool == Tool::Codex
            && let Some(id) = &entry.native_id
        {
            lookup
                .entry(id.as_str())
                .and_modify(|value| *value = None)
                .or_insert(Some(i));
        }
    }
    let roots: Vec<_> = index
        .entries
        .iter()
        .map(|entry| root_session(entry, &index.entries, &lookup))
        .collect();
    for (i, root) in roots.into_iter().enumerate() {
        if let Some(root) = root {
            index.entries[i].root_id = Some(index.entries[root].id);
            index.entries[root].agent_count += 1;
        }
    }
    let (entries, related) = std::mem::take(&mut index.entries)
        .into_iter()
        .partition::<Vec<_>, _>(|entry| entry.root_id.is_none());
    index.stats[0].shown -= related.len();
    index.entries = entries;
    index.related = related;
}

fn root_session(
    child: &Entry,
    entries: &[Entry],
    lookup: &HashMap<&str, Option<usize>>,
) -> Option<usize> {
    let mut parent = child.parent_id.as_deref()?;
    let id = child.native_id.as_deref()?;
    if child.tool != Tool::Codex || !crate::subagents::native_filename(child.tool, child.path(), id)
    {
        return None;
    }
    lookup.get(id).copied().flatten()?;
    let cwd = child.cwd.as_deref()?;
    for _ in 0..crate::subagents::MAX_GENERATIONS {
        let index = lookup.get(parent).copied().flatten()?;
        let entry = &entries[index];
        if !same_directory(cwd, entry.cwd.as_deref()?) {
            return None;
        }
        if let Some(next) = &entry.parent_id {
            if !crate::subagents::native_filename(entry.tool, entry.path(), parent) {
                return None;
            }
            parent = next;
        } else {
            return entry.agent_source().map(|_| index);
        }
    }
    None
}

#[derive(Default)]
pub(in crate::session_history) struct Search {
    pub hits: HashMap<u64, String>,
    pub partial: bool,
}

fn snippet(text: &str, query: &str) -> Option<String> {
    let folded = text.to_lowercase();
    let offset = folded.find(query)?;
    let start = folded[..offset].chars().count().saturating_sub(36);
    let prefix = if start == 0 { "" } else { "…" };
    let part: String = text.chars().skip(start).take(128).collect();
    Some(format!(
        "{prefix}{}",
        part.split_whitespace().collect::<Vec<_>>().join(" ")
    ))
}

fn search_file(
    entry: &Entry,
    query: &str,
    current: &impl Fn() -> bool,
) -> io::Result<Option<String>> {
    if entry.adapter.is_some() {
        return super::super::adapters::search(entry, query, current);
    }
    let mut file = entry.file.open()?;
    let mut hit = None;
    if entry.spans.is_empty() {
        // 超出偏移缓存预算的会话仍需采用与计数一致的事件回退规则。
        let mut event = None;
        let mut official = false;
        transcript::read_lines(&mut file, current, |_, line| {
            if let Ok(Some((_, body, fallback))) = decode(entry.tool, line, None) {
                if fallback {
                    if !official && event.is_none() {
                        event = snippet(&body, query);
                    }
                } else {
                    official = true;
                    hit = snippet(&body, query);
                }
            }
            hit.is_none()
        })?;
        if !official {
            hit = event;
        }
    } else {
        let mut reader = BufReader::with_capacity(64 * 1024, &mut file);
        let mut previous = 0;
        let mut line = Vec::new();
        for range in entry.spans.iter() {
            if !current() {
                return Err(io::ErrorKind::Interrupted.into());
            }
            reader.seek_relative((range.start - previous) as i64)?;
            line.resize((range.end - range.start) as usize, 0);
            reader.read_exact(&mut line)?;
            previous = range.end;
            if let Some((_, body, _)) = decode(entry.tool, &line, None)?
                && let Some(text) = snippet(&body, query)
            {
                hit = Some(text);
                break;
            }
        }
    }
    entry.file.verify(&file)?;
    Ok(hit)
}

pub(in crate::session_history) fn search(
    entries: &[Entry],
    query: &str,
    current: impl Fn() -> bool,
) -> Search {
    let mut result = Search::default();
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return result;
    }
    for entry in entries {
        if !current() {
            return Search::default();
        }
        result.partial |= entry.partial;
        match search_file(entry, &query, &current) {
            Ok(Some(text)) => {
                result.hits.insert(entry.id, text);
            }
            Ok(None) => {}
            Err(_) => result.partial = true,
        }
    }
    if !current() {
        return Search::default();
    }
    result
}
