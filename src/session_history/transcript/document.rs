use super::{
    Kind, View,
    decode::{self, Block},
    reader::Entry,
};
use crate::session_history::{
    adapters::{self, Role},
    usage,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::Value;
use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

const MAX_EVENTS: usize = 120_000;
const MAX_PAGE_TEXT: usize = 32 * 1024;
pub(super) const PAGE: usize = 160;

struct Location {
    offset: u64,
    len: u32,
    part: u32,
}

// 一条 JSONL 可能产生消息、多个工具调用和文件变更；正反向翻页或搜索均只解码一次。
struct LineReader {
    file: File,
    offset: Option<u64>,
    parts: Vec<Block>,
}

impl LineReader {
    fn open(doc: &Document) -> io::Result<Self> {
        Ok(Self {
            file: doc.item.file.open()?,
            offset: None,
            parts: Vec::new(),
        })
    }

    fn load<'a>(&'a mut self, doc: &'a Document, index: usize) -> io::Result<&'a Block> {
        if let Some(parts) = &doc.projected {
            return parts
                .get(index)
                .ok_or_else(|| io::ErrorKind::InvalidData.into());
        }
        let event = doc.events.get(index).ok_or(io::ErrorKind::InvalidData)?;
        let pos = &event.source;
        if self.offset != Some(pos.offset) {
            self.file.seek(SeekFrom::Start(pos.offset))?;
            let mut bytes = vec![0u8; pos.len as usize];
            self.file.read_exact(&mut bytes)?;
            self.parts = decode::blocks_ex(
                doc.item.tool,
                &record(&bytes)?,
                doc.item.is_claude_subagent(),
            );
            self.offset = Some(pos.offset);
        }
        self.parts
            .get(pos.part as usize)
            .filter(|part| part.kind == event.kind)
            .ok_or_else(|| io::ErrorKind::InvalidData.into())
    }
}

pub(in crate::session_history) struct Event {
    source: Location,
    pub kind: Kind,
    pub turn: usize,
    pub time: String,
    pub usage: Option<[u64; 3]>,
    pub model: Option<String>,
    fallback: bool,
}

pub(in crate::session_history) struct Document {
    // 非逐行来源不能用 JSONL 偏移定位；只保留当前会话的有界投影，关闭详情即释放。
    projected: Option<Vec<Block>>,
    pub item: Entry,
    pub events: Vec<Event>,
    pub partial: bool,
    pub messages: usize,
    pub calls: usize,
    pub errors: usize,
    pub changes: usize,
    pub turns: usize,
}

#[derive(Default)]
pub(in crate::session_history) struct Page {
    pub start: usize,
    pub cards: Vec<Card>,
}

pub(in crate::session_history) struct Card {
    pub index: usize,
    pub label: String,
    pub body: String,
    pub clipped: bool,
}

fn record(bytes: &[u8]) -> io::Result<Value> {
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).map_err(Into::into)
}

fn active(current: &impl Fn() -> bool) -> io::Result<()> {
    if current() {
        Ok(())
    } else {
        Err(io::ErrorKind::Interrupted.into())
    }
}

fn add_usage(dst: &mut Option<[u64; 3]>, delta: [u64; 3]) {
    let cur = dst.get_or_insert([0; 3]);
    cur[0] = cur[0].saturating_add(delta[0]);
    cur[1] = cur[1].saturating_add(delta[1]);
    cur[2] = cur[2].saturating_add(delta[2]);
}

fn claude_turn_usage(row: &Value) -> (Option<[u64; 3]>, Option<String>) {
    let msg = &row["message"];
    let model = msg["model"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "<synthetic>")
        .map(str::to_owned);
    let Some(u) = msg.get("usage").filter(|v| v.is_object()) else {
        return (None, model);
    };
    let in_t = u["input_tokens"].as_u64().unwrap_or(0);
    let out_t = u["output_tokens"].as_u64().unwrap_or(0);
    let cache_t = u["cache_read_input_tokens"]
        .as_u64()
        .unwrap_or(0)
        .saturating_add(u["cache_creation_input_tokens"].as_u64().unwrap_or(0));
    let usage = (in_t > 0 || out_t > 0 || cache_t > 0).then_some([in_t, out_t, cache_t]);
    (usage, model)
}

impl Document {
    pub fn scan(item: Entry, current: &impl Fn() -> bool) -> io::Result<Self> {
        let mut file = item.file.open()?;
        let mut events = Vec::new();
        let mut partial = false;
        let mut real = false;
        let zone = TimeZone::system();
        let mut projected = None;
        if item.adapter.is_some() {
            let data = adapters::read(&item, current)?;
            let mut blocks = Vec::with_capacity(data.messages.len());
            partial = data.partial;
            for msg in data.messages {
                let kind = match msg.role {
                    Role::User => Kind::User,
                    Role::Assistant => Kind::Assistant,
                    Role::Call => Kind::Call,
                    Role::Result => Kind::Result,
                    Role::Error => Kind::Error,
                };
                let time = msg
                    .timestamp
                    .map(|t| t.to_zoned(zone.clone()).strftime("%m/%d %H:%M").to_string())
                    .unwrap_or_default();
                events.push(Event {
                    source: Location {
                        offset: 0,
                        len: 0,
                        part: 0,
                    },
                    kind,
                    turn: 0,
                    time,
                    usage: None,
                    model: None,
                    fallback: false,
                });
                blocks.push(Block {
                    kind,
                    body: msg.text,
                    label: msg.label,
                    fallback: false,
                });
            }
            projected = Some(blocks);
        } else {
            let allow_sidechain = item.is_claude_subagent();
            let mut claude_turns: HashMap<(String, Option<String>), (Option<[u64; 3]>, Option<String>, Option<usize>)> =
                HashMap::new();
            let mut active_model: Option<String> = None;
            let mut codex_last = [0u64; 3];
            let mut codex_high = 0u64;
            let mut last_official_assistant: Option<usize> = None;
            let mut last_fallback_assistant: Option<usize> = None;
            let mut pending_official_usage: Option<[u64; 3]> = None;
            let mut pending_fallback_usage: Option<[u64; 3]> = None;

            let limited = decode::read_lines(&mut file, current, |offset, line| {
                if line.iter().all(u8::is_ascii_whitespace) {
                    return true;
                }
                let Ok(row) = record(line) else {
                    partial = true;
                    return true;
                };
                if item.tool == crate::model::Tool::Codex
                    && row["type"] == "turn_context"
                    && let Some(m) = row["payload"]["model"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                {
                    active_model = Some(m.to_owned());
                }

                let time = decode::record_timestamp(&row)
                    .and_then(|ms| Timestamp::from_millisecond(ms).ok())
                    .map(|t| t.to_zoned(zone.clone()).strftime("%m/%d %H:%M").to_string())
                    .unwrap_or_default();

                let parts = decode::blocks_ex(item.tool, &row, allow_sidechain);
                let start_idx = events.len();
                let mut line_assistant = None;
                for (part, block) in parts.into_iter().enumerate() {
                    if events.len() >= MAX_EVENTS {
                        partial = true;
                        return false;
                    }
                    real |= block.kind.message() && !block.fallback;
                    let idx = events.len();
                    let mut model = None;
                    let mut usage = None;
                    if block.kind == Kind::User {
                        if block.fallback {
                            last_fallback_assistant = None;
                            pending_fallback_usage = None;
                        } else {
                            last_official_assistant = None;
                            pending_official_usage = None;
                        }
                    } else if block.kind == Kind::Assistant {
                        if line_assistant.is_none() {
                            line_assistant = Some(idx);
                        }
                        if item.tool == crate::model::Tool::Codex {
                            model = active_model.clone();
                            if block.fallback {
                                last_fallback_assistant = Some(idx);
                                usage = pending_fallback_usage.take();
                            } else {
                                last_official_assistant = Some(idx);
                                usage = pending_official_usage.take();
                            }
                        }
                    }
                    events.push(Event {
                        source: Location {
                            offset,
                            len: line.len() as u32,
                            part: part as u32,
                        },
                        kind: block.kind,
                        turn: 0,
                        time: time.clone(),
                        usage,
                        model,
                        fallback: block.fallback,
                    });
                }

                if item.tool == crate::model::Tool::Claude
                    && row["isMeta"] != true
                    && (allow_sidechain || row["isSidechain"] != true)
                    && row["type"] == "assistant"
                    && row["message"]["role"] == "assistant"
                {
                    let (u, m) = claude_turn_usage(&row);
                    if let Some(msg_id) = row["message"]["id"].as_str().filter(|s| !s.is_empty()) {
                        let req_id = row["requestId"]
                            .as_str()
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned);
                        let entry = claude_turns
                            .entry((msg_id.to_owned(), req_id))
                            .or_insert((None, None, None));
                        if u.is_some() {
                            entry.0 = u;
                        }
                        if m.is_some() {
                            entry.1 = m;
                        }
                        if line_assistant.is_some() {
                            entry.2 = line_assistant;
                        }
                    } else if let Some(idx) = line_assistant.or_else(|| {
                        (start_idx < events.len())
                            .then(|| {
                                events[start_idx..]
                                    .iter()
                                    .position(|e| e.kind == Kind::Assistant)
                                    .map(|p| start_idx + p)
                            })
                            .flatten()
                    }) {
                        if u.is_some() {
                            events[idx].usage = u;
                        }
                        if m.is_some() {
                            events[idx].model = m;
                        }
                    }
                } else if item.tool == crate::model::Tool::Codex
                    && row["isMeta"] != true
                    && row["type"] == "event_msg"
                    && row["payload"]["type"] == "token_count"
                {
                    let total = &row["payload"]["info"]["total_token_usage"];
                    if total.is_object() {
                        let input = total["input_tokens"].as_u64().unwrap_or(0);
                        let cached = total["cached_input_tokens"].as_u64().unwrap_or(0);
                        let output = total["output_tokens"].as_u64().unwrap_or(0);
                        let now = [input, cached, output];
                        let high = total["total_tokens"]
                            .as_u64()
                            .unwrap_or_else(|| now[0].saturating_add(now[2]));
                        if high > codex_high
                            && now != codex_last
                            && now.iter().zip(codex_last).all(|(&n, old)| n >= old)
                            && now[1] - codex_last[1] <= now[0] - codex_last[0]
                        {
                            let d_cache = now[1] - codex_last[1];
                            let d_in = (now[0] - codex_last[0]) - d_cache;
                            let d_out = now[2] - codex_last[2];
                            let delta = [d_in, d_out, d_cache];
                            codex_last = now;
                            codex_high = high;
                            if delta != [0; 3] {
                                if let Some(idx) = last_official_assistant {
                                    add_usage(&mut events[idx].usage, delta);
                                } else {
                                    add_usage(&mut pending_official_usage, delta);
                                }
                                if let Some(idx) = last_fallback_assistant {
                                    add_usage(&mut events[idx].usage, delta);
                                } else {
                                    add_usage(&mut pending_fallback_usage, delta);
                                }
                            }
                        }
                    }
                }
                true
            })?;
            partial |= limited;
            for (_, (u, m, idx)) in claude_turns {
                if let Some(i) = idx {
                    if u.is_some() {
                        events[i].usage = u;
                    }
                    if m.is_some() {
                        events[i].model = m;
                    }
                }
            }
            if real {
                events.retain(|e| !e.fallback);
            }
        }
        let (mut turns, mut messages, mut calls, mut errors, mut changes) = (0, 0, 0, 0, 0);
        for event in &mut events {
            turns += usize::from(event.kind == Kind::User);
            event.turn = turns;
            messages += usize::from(event.kind.message());
            calls += usize::from(event.kind.call());
            errors += usize::from(event.kind == Kind::Error);
            changes += usize::from(event.kind == Kind::Change);
        }
        active(current)?;
        item.file.open()?;
        Ok(Self {
            projected,
            item,
            events,
            partial,
            messages,
            calls,
            errors,
            changes,
            turns,
        })
    }

    pub fn indexes(&self, view: View, filter: Filter, descending: bool) -> Vec<usize> {
        let mut indices: Vec<_> = self
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| visible(view, e.kind) && filter.shows(e.kind))
            .map(|(i, _)| i)
            .collect();
        if descending {
            indices.reverse();
        }
        indices
    }

    pub fn full(&self, index: usize) -> io::Result<String> {
        let text = LineReader::open(self)?.load(self, index)?.body.clone();
        self.item.file.open()?;
        Ok(text)
    }

    pub fn search(
        &self,
        indices: &[usize],
        query: &str,
        current: &impl Fn() -> bool,
    ) -> io::Result<Vec<usize>> {
        let mut hits = Vec::new();
        let mut file = LineReader::open(self)?;
        let needle = query.to_lowercase();
        for (position, index) in indices.iter().enumerate() {
            active(current)?;
            let block = file.load(self, *index)?;
            if block.body.to_lowercase().contains(&needle)
                || block.label.to_lowercase().contains(&needle)
            {
                hits.push(position);
            }
        }
        self.item.file.open()?;
        Ok(hits)
    }

    pub fn page(
        &self,
        indices: &[usize],
        position: usize,
        query: &str,
        current: &impl Fn() -> bool,
    ) -> io::Result<Page> {
        let mut file = LineReader::open(self)?;
        let start = position.min(indices.len().saturating_sub(1)) / PAGE * PAGE;
        let mut cards = Vec::new();
        for &index in indices.iter().skip(start).take(PAGE) {
            active(current)?;
            let block = file.load(self, index)?;
            let clipped = block.body.len() > MAX_PAGE_TEXT;
            let range = snippet(&block.body, query, MAX_PAGE_TEXT);
            cards.push(Card {
                index,
                label: block.label.clone(),
                body: block.body[range].to_owned(),
                clipped,
            });
        }
        self.item.file.open()?;
        Ok(Page { start, cards })
    }

    pub fn usage(&self, current: &impl Fn() -> bool) -> io::Result<Option<usage::Report>> {
        if self.item.adapter.is_some() || self.item.is_claude_subagent() {
            return Ok(None);
        }
        let report = if let Some(id) = self.item.native_id.as_deref() {
            let mut file = self.item.file.open()?;
            usage::linked_sample(self.item.tool, id, &mut file, None, current)
                .ok()
                .flatten()
                .map(|s| s.report().clone())
        } else {
            Some(usage::scan_history(
                std::slice::from_ref(&self.item),
                false,
                current,
            ))
        };
        self.item.file.open()?;
        active(current)?;
        Ok(report)
    }
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub(in crate::session_history) enum Filter {
    #[default]
    All,
    Errors,
    Files,
    Tools,
}

impl Filter {
    fn shows(self, kind: Kind) -> bool {
        match self {
            Self::All => true,
            Self::Errors => kind == Kind::Error,
            Self::Files => kind == Kind::Change,
            Self::Tools => kind.call(),
        }
    }
}

fn visible(view: View, kind: Kind) -> bool {
    match view {
        View::Conversation => kind.message(),
        View::Raw | View::Process => true,
        View::Canvas => kind != Kind::Result && kind != Kind::Context,
        View::Context => false,
        View::Tools => kind.call() || matches!(kind, Kind::Result | Kind::Error),
        View::Changes => kind == Kind::Change,
        View::Subtasks => kind == Kind::Task,
        View::Prompts => kind == Kind::User,
    }
}

// 匹配区间必须是原字符串的 UTF-8 边界。大小写映射可能改变字节长度。
pub(super) fn ranges(body: &str, query: &str, max: usize) -> Vec<Range<usize>> {
    if query.is_empty() || body.is_empty() {
        return Vec::new();
    }
    let needle = query.to_lowercase();
    let lower = body.to_lowercase();
    let matches = lower.match_indices(&needle).take(max);
    if body.is_ascii() || lower == body {
        return matches.map(|(start, s)| start..start + s.len()).collect();
    }
    let mut result = Vec::new();
    let mut lower_pos = 0;
    let mut iter = body.char_indices();
    for (pos, s) in matches {
        let mut start = body.len();
        let mut end = 0;
        for (offset, c) in iter.by_ref() {
            lower_pos += c.to_lowercase().map(char::len_utf8).sum::<usize>();
            if lower_pos > pos {
                start = start.min(offset);
            }
            if lower_pos >= pos + s.len() {
                end = offset + c.len_utf8();
                break;
            }
        }
        if start < end {
            result.push(start..end);
        }
    }
    result
}

pub(super) fn snippet(body: &str, query: &str, bytes: usize) -> Range<usize> {
    if body.len() <= bytes {
        return 0..body.len();
    }
    let hit = ranges(body, query, 1).first().map_or(0, |r| r.start);
    let start = body.floor_char_boundary(hit.saturating_sub(bytes / 4));
    start..body.floor_char_boundary(start + bytes)
}

#[test]
fn projected_copilot_detail_keeps_tool_calls_separate_from_conversation() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("demo");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("events.jsonl"),r#"{"type":"user.message","data":{"content":"你好"}}
{"type":"assistant.message","data":{"content":"已处理","toolRequests":[{"name":"Read","toolCallId":"r","arguments":{"path":"sample"}}]}}
{"type":"tool.execution_start","data":{"toolCallId":"r","toolName":"Read","arguments":{"path":"sample"}}}
{"type":"tool.execution_complete","data":{"toolCallId":"r","result":{"detailedContent":"完成"}}}"#).unwrap();
    let (entries, _) = adapters::scan(
        adapters::Kind::Copilot,
        root.path(),
        vec![],
        crate::session_history::reader::ScanMode::Fast,
        &|| true,
    );
    let doc = Document::scan(entries[0].clone(), &|| true).unwrap();
    assert_eq!((doc.turns, doc.messages, doc.calls), (1, 2, 1));
    assert_eq!(doc.indexes(View::Conversation, Filter::All, false), [0, 1]);
    let tools = doc.indexes(View::Tools, Filter::All, false);
    assert_eq!(doc.full(tools[1]).unwrap(), "完成");
    assert_eq!(doc.search(&tools, "sample", &|| true).unwrap(), [0]);
    assert!(doc.usage(&|| true).unwrap().is_none());
}
