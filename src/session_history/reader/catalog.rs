//! 历史索引只缓存标题、身份和对话的文件偏移。打开详情或搜索前始终重新核对原件。
use super::{Candidate, Entry, Index, Sources, TOOLS, collect, same_directory};
use crate::{model::Tool, session_history::transcript};
use sha1::{Digest, Sha1};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, BufReader, Read, Seek, SeekFrom},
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

fn decode_line(
    tool: Tool,
    line: &[u8],
    allow_sidechain: bool,
) -> serde_json::Result<Option<(bool, String, bool)>> {
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    if line.iter().all(u8::is_ascii_whitespace) {
        return Ok(None);
    }
    serde_json::from_slice(line).map(|record| transcript::dialogue_ex(tool, &record, allow_sidechain))
}

fn format_when(
    updated_ms: Option<i64>,
    modified: SystemTime,
    zone: &jiff::tz::TimeZone,
) -> String {
    updated_ms
        .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
        .or_else(|| jiff::Timestamp::try_from(modified).ok())
        .map(|ts| {
            ts.to_zoned(zone.clone())
                .strftime("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

struct InspectAccum {
    messages: Messages,
    events: Messages,
    official_records: usize,
    fallback_records: usize,
    last_ts: Option<i64>,
    complete_end: u64,
    malformed: bool,
}

impl InspectAccum {
    fn new(initial_ts: Option<i64>, initial_end: u64) -> Self {
        Self {
            messages: Messages::default(),
            events: Messages::default(),
            official_records: 0,
            fallback_records: 0,
            last_ts: initial_ts,
            complete_end: initial_end,
            malformed: false,
        }
    }

    fn ingest(
        &mut self,
        tool: Tool,
        reader: &mut std::fs::File,
        file_size: u64,
        budget: usize,
        allow_sidechain: bool,
        current: &impl Fn() -> bool,
    ) -> io::Result<bool> {
        transcript::read_lines(reader, current, |at, line| {
            let end = at + line.len() as u64;
            if end < file_size {
                self.complete_end = end + 1;
            }
            match transcript::inspect_line(tool, line, allow_sidechain) {
                Ok(Some(row)) => {
                    if let Some(ms) = row.timestamp_ms {
                        self.last_ts = Some(self.last_ts.map_or(ms, |prev| prev.max(ms)));
                    }
                    if let Some((user, text, fallback)) = row.dialogue {
                        // Codex 的 event_msg 通常重复 response_item，只有整个文件无正式消息时才采用。
                        let range = at..end;
                        if !fallback {
                            self.messages.record(user, &text, range, budget);
                        } else if self.messages.count == 0 {
                            self.events.record(user, &text, range, budget);
                        }
                    }
                    let (counts, rec_fallback) = row.counts_as_record;
                    if counts {
                        if rec_fallback {
                            self.fallback_records += 1;
                        } else {
                            self.official_records += 1;
                        }
                    }
                }
                Ok(None) => {}
                Err(_) => self.malformed = true,
            }
            true
        })
    }
}

fn inspect(
    tool: Tool,
    root: &Path,
    mut file: Candidate,
    budget: usize,
    allow_sidechain: bool,
    expected_parent: Option<&str>,
    fallback_cwd: Option<&Path>,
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
    let mut malformed = false;
    let limited = transcript::read_lines(&mut reader, current, |at, line| {
        match decode(tool, line) {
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
        if let (Some(cwd), Some(parent_cwd)) = (head.cwd.as_deref(), fallback_cwd)
            && !same_directory(cwd, parent_cwd)
        {
            return Ok(None);
        }
    }
    reader.rewind()?;
    let file_size = file.size;
    let mut acc = InspectAccum::new(None, 0);
    let limited = acc.ingest(tool, &mut reader, file_size, budget, allow_sidechain, current)?;
    file.verify(&reader)?;
    let use_events = acc.messages.count == 0;
    let fallback_events = tool == Tool::Codex
        && use_events
        && acc.official_records == 0
        && (acc.events.count > 0 || acc.fallback_records > 0);
    let messages = if use_events { acc.events } else { acc.messages };
    let record_count = if acc.official_records > 0 {
        acc.official_records
    } else {
        acc.fallback_records
    }
    .max(messages.count);

    if messages.count == 0
        && record_count == 0
        && head.parent_id.is_none()
        && expected_parent.is_none()
        && (!head.limited || head.cwd.is_none())
    {
        if limited || acc.malformed || head.limited {
            return Err(io::ErrorKind::InvalidData.into());
        }
        return Ok(None);
    }

    let subagent_id = expected_parent.map(|_| {
        file.path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_owned()
    });
    let native = if subagent_id.is_some() {
        subagent_id.as_deref()
    } else {
        head.identity.value()
    };
    let title = if messages.title.is_empty() {
        subagent_id.clone().unwrap_or_default()
    } else {
        messages.title
    };
    let cwd = head.cwd.or_else(|| fallback_cwd.map(Path::to_path_buf));
    let can_append = !limited && !acc.malformed && acc.complete_end == file_size;
    let (inspected_offset, tail_stamp) = if can_append {
        (file_size, boundary_digest(&mut reader, file_size).ok())
    } else {
        (0, None)
    };
    let parent_id = expected_parent.map(str::to_owned).or(head.parent_id);

    Ok(Some(Entry {
        adapter: None,
        id: key(tool, &file.path, native),
        tool,
        title,
        when: String::new(),
        branch: head.branch,
        root: root.to_owned(),
        native_source: false,
        parent_id,
        root_id: None,
        agent_count: 0,
        native_id: native.map(str::to_owned),
        cwd,
        message_count: messages.count,
        record_count,
        updated_ms: acc.last_ts,
        partial: limited || acc.malformed,
        spans: messages.spans.into(),
        file,
        inspected_offset,
        tail_stamp,
        sidecar_stamp: None,
        fallback_events,
    }))
}

fn try_inspect_append(
    tool: Tool,
    old: &Entry,
    mut file: Candidate,
    budget: usize,
    allow_sidechain: bool,
    current: &impl Fn() -> bool,
) -> io::Result<Option<Entry>> {
    if old.partial
        || old.inspected_offset == 0
        || old.inspected_offset != old.file.size
        || file.size <= old.inspected_offset
    {
        return Ok(None);
    }
    let Some(expected_tail) = old.tail_stamp else {
        return Ok(None);
    };
    let mut reader = file.open()?;
    let fid = crate::files::text_buffer::identity(&reader)?.0;
    if let Some(prev_fid) = old.file.file_id
        && fid != prev_fid
    {
        return Ok(None);
    }
    file.file_id = Some(fid);
    if boundary_digest(&mut reader, old.inspected_offset).ok() != Some(expected_tail) {
        return Ok(None);
    }
    reader.seek(SeekFrom::Start(old.inspected_offset))?;

    let file_size = file.size;
    let mut acc = InspectAccum::new(old.updated_ms, old.inspected_offset);
    let limited = acc.ingest(tool, &mut reader, file_size, budget, allow_sidechain, current)?;
    if limited || acc.malformed {
        return Ok(None);
    }
    file.verify(&reader)?;

    let (added, added_records) = if old.fallback_events {
        // 之前仅有旧版 Codex event_msg，一旦增量出现正式消息/工具记录则回退全量解析避免混计。
        if acc.messages.count > 0 || acc.official_records > 0 {
            return Ok(None);
        }
        (acc.events, acc.fallback_records)
    } else if tool == Tool::Codex
        && old.message_count == 0
        && old.record_count == 0
        && (acc.events.count > 0 || acc.fallback_records > 0)
        && acc.messages.count == 0
        && acc.official_records == 0
    {
        return Ok(None);
    } else {
        (acc.messages, acc.official_records)
    };

    let mut next = old.clone();
    next.file = file;
    next.message_count += added.count;
    next.record_count = (next.record_count.max(old.message_count) + added_records).max(next.message_count);
    next.updated_ms = acc.last_ts;
    if next.title.is_empty() && !added.title.is_empty() {
        next.title = added.title;
    }
    if !next.spans.is_empty() {
        if next.spans.len() + added.spans.len() <= budget && !added.spans.is_empty() {
            let mut spans = next.spans.to_vec();
            spans.extend(added.spans);
            next.spans = spans.into();
        } else if next.spans.len() + added.spans.len() > budget {
            next.spans = Default::default();
        }
    }
    let (inspected_offset, tail_stamp) = if acc.complete_end == file_size {
        (file_size, boundary_digest(&mut reader, file_size).ok())
    } else {
        (0, None)
    };
    next.inspected_offset = inspected_offset;
    next.tail_stamp = tail_stamp;
    Ok(Some(next))
}

fn collect_claude_subagents(parent: &Entry, stats: &mut Stats) -> Vec<Candidate> {
    let Some(parent_native) = parent.native_id.as_deref() else {
        return Vec::new();
    };
    if !crate::subagents::native_filename(Tool::Claude, parent.path(), parent_native) {
        return Vec::new();
    }
    let sub_dir = parent.file.path.with_extension("").join("subagents");
    if !directory(&sub_dir) {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&sub_dir) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for item in entries {
        let Ok(item) = item else {
            stats.skipped += 1;
            continue;
        };
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            stats.skipped += 1;
            continue;
        };
        if is_link(&meta) || !meta.is_file() {
            if is_link(&meta) {
                stats.skipped += 1;
            }
            continue;
        }
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(child_id) = name
            .strip_prefix("agent-")
            .and_then(|s| s.strip_suffix(".jsonl"))
        else {
            continue;
        };
        if !crate::subagents::valid_child(child_id) {
            continue;
        }
        found.push(Candidate {
            path,
            file_id: None,
            modified: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            size: meta.len(),
        });
    }
    found.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    if found.len() > crate::subagents::MAX_FILES {
        stats.limited = true;
        found.truncate(crate::subagents::MAX_FILES);
    }
    found
}

fn reuse_matches(old: &Entry, root: &Path, file: &Candidate, mode: ScanMode) -> bool {
    old.root == root
        && old.file.modified != SystemTime::UNIX_EPOCH
        && old.file.modified == file.modified
        && old.file.size == file.size
        && match mode {
            ScanMode::Fast => true,
            ScanMode::Verify => old
                .file
                .open()
                .and_then(|f| old.file.verify(&f))
                .is_ok(),
        }
}

const PARALLEL_SCAN_THRESHOLD: usize = 16;

struct ResolvedItem<'a> {
    slot: usize,
    tool: Tool,
    root: &'a Path,
    native_source: bool,
    outcome: std::io::Result<Option<Entry>>,
}

struct PendingTask<'a> {
    idx: usize,
    slot: usize,
    tool: Tool,
    root: &'a Path,
    native_source: bool,
    file: Candidate,
    cached: Option<Entry>,
}

struct IngestCtx<'a> {
    result: &'a mut Index,
    claude_related: &'a mut Vec<Entry>,
    seen: &'a mut HashSet<u64>,
    budget: &'a mut usize,
    zone: &'a jiff::tz::TimeZone,
    project: Option<&'a Path>,
    previous: &'a mut HashMap<(&'static str, std::path::PathBuf), Entry>,
    mode: ScanMode,
}

fn resolve_candidate(
    tool: Tool,
    root: &Path,
    file: Candidate,
    cached: Option<Entry>,
    mode: ScanMode,
    budget: usize,
    subagent: bool,
    parent_id: Option<&str>,
    fallback_cwd: Option<&Path>,
    current: &impl Fn() -> bool,
) -> std::io::Result<Option<Entry>> {
    let parent_matches = |entry: &Entry| {
        !subagent || parent_id.is_some_and(|pid| entry.parent_id.as_deref() == Some(pid))
    };
    if let Some(entry) = cached {
        if reuse_matches(&entry, root, &file, mode) && parent_matches(&entry) {
            return Ok(Some(entry));
        }
        if entry.root == root && parent_matches(&entry) {
            if let Some(appended) =
                try_inspect_append(tool, &entry, file.clone(), budget, subagent, current)?
            {
                return Ok(Some(appended));
            }
        }
    }
    inspect(
        tool,
        root,
        file,
        budget,
        subagent,
        parent_id,
        fallback_cwd,
        current,
    )
}

fn flush_partial<'a>(
    partial_out: Option<&mut Vec<Entry>>,
    result: &mut Index,
    claude_related: &mut Vec<Entry>,
    outcomes: &mut [Option<ResolvedItem<'_>>],
    pending: impl IntoIterator<Item = PendingTask<'a>>,
    previous: &mut HashMap<(&'static str, std::path::PathBuf), Entry>,
    extras: &mut HashMap<super::super::adapters::Kind, Vec<Entry>>,
) {
    let Some(out) = partial_out else {
        return;
    };
    out.clear();
    out.extend(std::mem::take(&mut result.entries));
    out.extend(std::mem::take(&mut result.related));
    out.extend(std::mem::take(claude_related));
    for slot in outcomes.iter_mut() {
        if let Some(ResolvedItem {
            outcome: Ok(Some(entry)),
            ..
        }) = slot.take()
        {
            out.push(entry);
        }
    }
    for task in pending {
        if let Some(entry) = task.cached {
            out.push(entry);
        }
    }
    out.extend(previous.drain().map(|(_, entry)| entry));
    out.extend(extras.drain().flat_map(|(_, entries)| entries));
}

fn ingest_resolved(
    ctx: &mut IngestCtx<'_>,
    resolved: ResolvedItem<'_>,
    current: &impl Fn() -> bool,
) -> bool {
    let stats = &mut ctx.result.stats[resolved.slot];
    let mut item = match resolved.outcome {
        Ok(Some(item)) => item,
        Ok(None) => return true,
        Err(_) => {
            stats.skipped += 1;
            return true;
        }
    };
    if ctx
        .project
        .is_some_and(|p| !item.cwd.as_ref().is_some_and(|cwd| same_directory(cwd, p)))
    {
        return true;
    }
    if !ctx.seen.insert(item.id) {
        stats.skipped += 1;
        return true;
    }
    if item.spans.len() > *ctx.budget {
        item.spans = Default::default();
    }
    *ctx.budget -= item.spans.len();
    // 修改 CLI Home 或增删父项不能沿用旧的可续聊标志或子项数。
    item.native_source = resolved.native_source;
    item.root_id = None;
    item.agent_count = 0;
    item.when = format_when(item.updated_ms, item.file.modified, ctx.zone);

    if resolved.tool == Tool::Claude
        && item.parent_id.is_none()
        && let Some(parent_native) = item.native_id.clone()
    {
        let sub_files = collect_claude_subagents(&item, stats);
        for sub_file in sub_files {
            if !current() {
                ctx.result.entries.push(item);
                return false;
            }
            let sub_cached = ctx
                .previous
                .remove(&(Tool::Claude.command(), sub_file.path.clone()));
            let sub_item = resolve_candidate(
                Tool::Claude,
                resolved.root,
                sub_file,
                sub_cached,
                ctx.mode,
                *ctx.budget,
                true,
                Some(&parent_native),
                item.cwd.as_deref(),
                current,
            );
            if !current() {
                if let Ok(Some(mut sub)) = sub_item {
                    sub.root_id = Some(item.id);
                    ctx.claude_related.push(sub);
                }
                ctx.result.entries.push(item);
                return false;
            }
            let mut sub = match sub_item {
                Ok(Some(sub)) => sub,
                Ok(None) => continue,
                Err(_) => {
                    stats.skipped += 1;
                    continue;
                }
            };
            if !ctx.seen.insert(sub.id) {
                continue;
            }
            if sub.spans.len() > *ctx.budget {
                sub.spans = Default::default();
            }
            *ctx.budget -= sub.spans.len();
            sub.native_source = false;
            sub.root_id = Some(item.id);
            sub.agent_count = 0;
            sub.when = format_when(sub.updated_ms, sub.file.modified, ctx.zone);
            item.agent_count += 1;
            ctx.claude_related.push(sub);
        }
    }

    stats.shown += 1;
    ctx.result.entries.push(item);
    true
}

#[cfg(test)]
pub(in crate::session_history) fn catalog(
    sources: &Sources,
    project: Option<&Path>,
    previous: Index,
    current: impl Fn() -> bool,
    progress: impl FnMut(usize, usize, &[Entry]),
) -> Index {
    catalog_collect(
        sources,
        project,
        previous,
        ScanMode::Verify,
        current,
        progress,
        None,
    )
}

#[cfg(test)]
pub(in crate::session_history) fn catalog_with_mode(
    sources: &Sources,
    project: Option<&Path>,
    previous: Index,
    mode: ScanMode,
    current: impl Fn() -> bool,
    progress: impl FnMut(usize, usize, &[Entry]),
) -> Index {
    catalog_collect(sources, project, previous, mode, current, progress, None)
}

pub(in crate::session_history) fn catalog_collect(
    sources: &Sources,
    project: Option<&Path>,
    previous: Index,
    mode: ScanMode,
    current: impl Fn() -> bool,
    mut progress: impl FnMut(usize, usize, &[Entry]),
    partial_out: Option<&mut Vec<Entry>>,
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

    let mut outcomes: Vec<Option<ResolvedItem<'_>>> = Vec::with_capacity(total);
    let mut pending: Vec<PendingTask<'_>> = Vec::new();
    for (slot, tool, root, files) in work {
        let native_source = resume::native_source(tool, root, sources.home(tool));
        for file in files {
            let idx = outcomes.len();
            let cached = previous.remove(&(tool.command(), file.path.clone()));
            if let Some(entry) = cached.as_ref()
                && reuse_matches(entry, root, &file, mode)
            {
                outcomes.push(Some(ResolvedItem {
                    slot,
                    tool,
                    root,
                    native_source,
                    outcome: Ok(cached),
                }));
            } else {
                outcomes.push(None);
                pending.push(PendingTask {
                    idx,
                    slot,
                    tool,
                    root,
                    native_source,
                    file,
                    cached,
                });
            }
        }
    }

    let zone = jiff::tz::TimeZone::system();
    let mut seen = HashSet::new();
    let mut budget = OFFSET_BUDGET;
    let mut claude_related = Vec::new();
    if !current() {
        flush_partial(
            partial_out,
            &mut result,
            &mut claude_related,
            &mut outcomes,
            pending,
            &mut previous,
            &mut extras,
        );
        return Index::default();
    }

    let mut next_idx = 0;
    let mut done = 0;
    progress(done, total, &result.entries);
    for (slot, tool, root, files) in work {
        let stats = &mut result.stats[slot];
        let native_source = root.native;
        let root = root.path.as_path();
        for file in files {
            if !current() {
                return Index::default();
            }
            let old = previous
                .remove(&(tool.command(), file.path.clone()))
                .filter(|old| {
                    old.root == root
                        && old.file.modified != SystemTime::UNIX_EPOCH
                        && old.file.modified == file.modified
                        && old.file.size == file.size
                        && old.file.open().is_ok()
                });
            let item = if let Some(entry) = old {
                Ok(Some(entry))
            } else {
                inspect(tool, root, file, budget, &current)
            };
            *next_idx += 1;
            *done += 1;
            if !ingest_resolved(ctx, resolved, &current) {
                return false;
            }
        }
        true
    };

    let mut ctx = IngestCtx {
        result: &mut result,
        claude_related: &mut claude_related,
        seen: &mut seen,
        budget: &mut budget,
        zone: &zone,
        project,
        previous: &mut previous,
        mode,
    };

    if !drain_ready(&mut ctx, &mut outcomes, &mut next_idx, &mut done) {
        flush_partial(
            partial_out,
            ctx.result,
            ctx.claude_related,
            &mut outcomes,
            pending,
            ctx.previous,
            &mut extras,
        );
        return Index::default();
    }
    if done > 0 {
        progress(done, total, &ctx.result.entries);
    }

    if pending.len() < PARALLEL_SCAN_THRESHOLD {
        let mut pending_iter = pending.into_iter();
        while let Some(task) = pending_iter.next() {
            if !current() {
                flush_partial(
                    partial_out,
                    ctx.result,
                    ctx.claude_related,
                    &mut outcomes,
                    std::iter::once(task).chain(pending_iter),
                    ctx.previous,
                    &mut extras,
                );
                return Index::default();
            }
            let outcome = resolve_candidate(
                task.tool,
                task.root,
                task.file,
                task.cached,
                mode,
                *ctx.budget,
                false,
                None,
                None,
                &current,
            );
            outcomes[task.idx] = Some(ResolvedItem {
                slot: task.slot,
                tool: task.tool,
                root: task.root,
                native_source: task.native_source,
                outcome,
            });
            if !current() {
                flush_partial(
                    partial_out,
                    ctx.result,
                    ctx.claude_related,
                    &mut outcomes,
                    pending_iter,
                    ctx.previous,
                    &mut extras,
                );
                return Index::default();
            }
            if !drain_ready(&mut ctx, &mut outcomes, &mut next_idx, &mut done) {
                flush_partial(
                    partial_out,
                    ctx.result,
                    ctx.claude_related,
                    &mut outcomes,
                    pending_iter,
                    ctx.previous,
                    &mut extras,
                );
                return Index::default();
            }
            progress(done, total, &ctx.result.entries);
        }
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(2)
            .clamp(2, 6);
        let chunk_len = workers * 4;
        let mut pending_iter = pending.into_iter();
        loop {
            let chunk: Vec<PendingTask<'_>> = pending_iter.by_ref().take(chunk_len).collect();
            if chunk.is_empty() {
                break;
            }
            if !current() {
                flush_partial(
                    partial_out,
                    ctx.result,
                    ctx.claude_related,
                    &mut outcomes,
                    chunk.into_iter().chain(pending_iter),
                    ctx.previous,
                    &mut extras,
                );
                return Index::default();
            }
            let chunk_budget = *ctx.budget;
            let batch_len = chunk.len();
            let queue = std::sync::Mutex::new(chunk.into_iter());
            let resolved_batch = std::sync::Mutex::new(Vec::with_capacity(batch_len));
            std::thread::scope(|scope| {
                for _ in 0..workers {
                    scope.spawn(|| {
                        let never_cancel = || true;
                        loop {
                            let task = match queue.lock() {
                                Ok(mut guard) => guard.next(),
                                Err(poisoned) => poisoned.into_inner().next(),
                            };
                            let Some(task) = task else {
                                break;
                            };
                            let outcome = resolve_candidate(
                                task.tool,
                                task.root,
                                task.file,
                                task.cached,
                                mode,
                                chunk_budget,
                                false,
                                None,
                                None,
                                &never_cancel,
                            );
                            let item = (
                                task.idx,
                                ResolvedItem {
                                    slot: task.slot,
                                    tool: task.tool,
                                    root: task.root,
                                    native_source: task.native_source,
                                    outcome,
                                },
                            );
                            match resolved_batch.lock() {
                                Ok(mut guard) => guard.push(item),
                                Err(poisoned) => poisoned.into_inner().push(item),
                            }
                        }
                    });
                }
            });
            for (idx, item) in resolved_batch
                .into_inner()
                .unwrap_or_else(|e| e.into_inner())
            {
                outcomes[idx] = Some(item);
            }
            if !current() {
                flush_partial(
                    partial_out,
                    ctx.result,
                    ctx.claude_related,
                    &mut outcomes,
                    pending_iter,
                    ctx.previous,
                    &mut extras,
                );
                return Index::default();
            }
            if !drain_ready(&mut ctx, &mut outcomes, &mut next_idx, &mut done) {
                flush_partial(
                    partial_out,
                    ctx.result,
                    ctx.claude_related,
                    &mut outcomes,
                    pending_iter,
                    ctx.previous,
                    &mut extras,
                );
                return Index::default();
            }
            progress(done, total, &ctx.result.entries);
        }
    }

    drop(ctx);
    if !current() {
        flush_partial(
            partial_out,
            &mut result,
            &mut claude_related,
            &mut outcomes,
            std::iter::empty(),
            &mut previous,
            &mut extras,
        );
        return Index::default();
    }
    for (i, kind) in super::super::adapters::Kind::ALL.into_iter().enumerate() {
        let Some(source) = sources.extra.get(&kind).filter(|v| v.enabled) else {
            continue;
        };
        if !current() {
            flush_partial(
                partial_out,
                &mut result,
                &mut claude_related,
                &mut outcomes,
                std::iter::empty(),
                &mut previous,
                &mut extras,
            );
            return Index::default();
        }
        let (entries, mut stats) = super::super::adapters::scan(
            kind,
            &source.path,
            extras.remove(&kind).unwrap_or_default(),
            mode,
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
    result.entries.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    group(&mut result);
    if !claude_related.is_empty() {
        result.related.extend(claude_related);
        result.related.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
    }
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
    index.stats[0].shown = index.stats[0].shown.saturating_sub(related.len());
    index.entries = entries;
    index.related.extend(related);
    index.related.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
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

fn can_prefilter_utf8(query: &str) -> bool {
    query.is_ascii()
        || !query.chars().any(|c| {
            !c.is_ascii()
                && (c.to_lowercase().next() != Some(c)
                    || c.to_uppercase().next() != Some(c)
                    || c.to_lowercase().count() != 1)
        })
}

fn line_might_match(line: &[u8], query: &str) -> bool {
    if query.is_empty() || !can_prefilter_utf8(query) || line.windows(2).any(|w| w == b"\\u") {
        return true;
    }
    let needle = query.as_bytes();
    line.len() >= needle.len()
        && line
            .windows(needle.len())
            .any(|w| w.eq_ignore_ascii_case(needle))
}

fn search_file(
    entry: &Entry,
    query: &str,
    current: &impl Fn() -> bool,
) -> io::Result<Option<String>> {
    if entry.adapter.is_some() {
        return super::super::adapters::search(entry, query, current);
    }
    let allow_sidechain = entry.is_claude_subagent();
    let mut file = entry.file.open()?;
    let mut hit = None;
    if entry.spans.is_empty() {
        // 超出偏移缓存预算的会话仍需采用与计数一致的事件回退规则。
        transcript::read_lines(&mut file, current, |_, line| {
            if !line_might_match(line, query) {
                return true;
            }
            if let Ok(Some((_, body, fallback))) = decode_line(entry.tool, line, allow_sidechain)
                && (!fallback || entry.fallback_events)
            {
                hit = snippet(&body, query);
            }
            hit.is_none()
        })?;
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
            if !line_might_match(&line, query) {
                continue;
            }
            if let Some((_, body, _)) = decode_line(entry.tool, &line, allow_sidechain)?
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
