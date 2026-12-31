//! 统一的对话结构：提问、回复、思考、步骤、改动、任务与用量，以及由它们得出的进度。
//! 各 CLI 的适配把自己的记录逐行记进来，界面只看这里的结果。
use super::{
    models::model_label,
    picture::{MAX_COUNT, Origin, Picture},
    step::Step,
    text::{clean, plain, string, tail},
};
use crate::{
    conversation::markdown::{self, Block},
    model::Tool,
};
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    sync::Arc,
};

const MAX_ITEMS: usize = 3000;
const MAX_TEXT: usize = 64 * 1024;
/// 图片内容最多留这么多，超过后从最早的开始放掉。
const MAX_HELD: usize = 64 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Compact,
    /// 用户中断了这一轮。
    Stopped,
    Notice,
    /// CLI 出错后自己在重试。
    Retry,
    Error,
    /// 后台任务有了结果，CLI 会接着做。
    Task,
}

#[derive(Clone)]
pub(crate) enum Body {
    Prompt {
        text: String,
        pictures: Vec<Picture>,
        /// 工作途中插入的一句，不算新的一轮。
        inserted: bool,
    },
    Reply {
        text: String,
        blocks: Arc<[Block]>,
        last: bool,
        /// 写这段回复的模型与思考强度，中途切换后各轮仍显示自己的。
        by: Option<Arc<str>>,
    },
    Thought {
        text: String,
        ms: Option<i64>,
    },
    Step(Step),
    Command {
        text: String,
        output: String,
    },
    Mark(Tone, String),
}

#[derive(Clone)]
pub(crate) struct Item {
    pub(crate) id: u64,
    /// 毫秒时间戳。
    pub(crate) at: Option<i64>,
    pub(crate) body: Body,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Waiting,
    Active,
    Done,
}

/// CLI 自己列的任务清单里的一项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Task {
    id: String,
    pub(crate) text: String,
    pub(crate) state: State,
}

/// 只由记录得出的进度，是否真的在跑还要结合终端与 Hook。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Progress {
    #[default]
    Idle,
    Sent,
    Thinking,
    Working,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Usage {
    /// 最近一次请求占用的上下文。
    pub(crate) used: u64,
    /// 窗口大小。Claude Code 的记录里没有。
    pub(crate) window: Option<u64>,
}

/// 最近一轮模型生成的输出速率（扣除工具执行时间，仅统计真实写入的 output_tokens）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Speed {
    /// 累计模型输出 token 数。
    pub(crate) tokens: u64,
    /// 累计模型生成耗时（毫秒）。
    pub(crate) ms: u64,
}

impl Speed {
    /// 每秒输出 token 数；样本过小或耗时过短时返回 None，避免算出失真尖峰。
    pub(crate) fn tps(self) -> Option<f64> {
        if self.tokens < 16 || self.ms < 250 {
            return None;
        }
        let rate = self.tokens as f64 / (self.ms as f64 / 1000.0);
        (rate.is_finite() && rate > 0.0 && rate < 10_000.0).then_some(rate)
    }
}

/// CLI 自己说模型、强度是什么的时刻。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Told {
    pub(crate) model: Option<i64>,
    pub(crate) effort: Option<i64>,
}

#[derive(Default)]
pub(crate) struct Log {
    pub(crate) items: Vec<Arc<Item>>,
    pub(crate) progress: Progress,
    /// 上一次真的有进展的时刻：提问、思考、步骤与回复。换模型这类本地命令不算。
    pub(crate) active: Option<i64>,
    /// CLI 上一次报告模型、强度换成什么的时刻。
    pub(crate) set: Told,
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) usage: Option<Usage>,
    /// 最近一轮有效的模型输出速率。
    pub(crate) speed: Option<Speed>,
    /// 最近一轮从提问到最新进展的耗时（毫秒）。
    pub(crate) last_turn_ms: Option<u64>,
    turn_start: Option<i64>,
    turn_speed: Speed,
    speed_anchor: Option<i64>,
    last_out_msg: Option<(String, u64)>,
    last_total_out: Option<u64>,
    /// 用户发出的条数，含插入的与本地命令，用来确认刚发的那句已写进记录。
    pub(crate) sent: usize,
    pub(crate) limited: bool,
    pub(crate) tasks: Vec<Task>,
    calls: HashMap<String, u64>,
    /// 新版 Codex 用 `exec` 运行一段脚本，脚本里的命令另有编号。这里是还没返回的那一段。
    pub(super) script: Option<String>,
    /// Antigravity 的结果不带编号，这里按顺序排着还没返回的调用。
    pub(super) waiting: VecDeque<String>,
    /// 转入后台的命令：任务编号对应的调用。
    pub(super) background: HashMap<String, String>,
    next: u64,
    pub(super) conflict: bool,
    /// 留着的图片内容一共多大。
    held: usize,
}

fn state(raw: &str) -> State {
    match raw {
        "completed" | "done" | "skipped" => State::Done,
        "in_progress" => State::Active,
        _ => State::Waiting,
    }
}

/// 任务编号有的写成数字，有的写成字符串。
pub(super) fn task_id(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::to_owned)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
}

pub(super) fn task_list(list: &Value, keys: &[&str]) -> Option<Vec<Task>> {
    let tasks: Vec<_> = list
        .as_array()?
        .iter()
        .take(64)
        .enumerate()
        .filter_map(|(index, item)| {
            let text = keys.iter().find_map(|k| item[*k].as_str())?;
            Some(Task {
                id: task_id(&item["id"]).unwrap_or_else(|| index.to_string()),
                text: clean(text, 200),
                state: state(string(&item["status"])),
            })
        })
        .collect();
    (!tasks.is_empty()).then_some(tasks)
}

fn pictures(body: &Body) -> &[Picture] {
    match body {
        Body::Prompt { pictures, .. } => pictures,
        Body::Step(step) => &step.pictures,
        _ => &[],
    }
}

fn weigh(pictures: &[Picture]) -> usize {
    pictures.iter().map(Picture::weight).sum()
}

impl Log {
    fn push(&mut self, at: Option<i64>, body: Body) -> u64 {
        let id = self.next;
        self.next += 1;
        self.items.push(Arc::new(Item { id, at, body }));
        id
    }

    /// 从头部整轮裁掉，避免留下没有提问的半轮。
    pub(crate) fn trim(&mut self) {
        self.release(MAX_HELD);
        if self.items.len() <= MAX_ITEMS {
            return;
        }
        let excess = self.items.len() - MAX_ITEMS;
        let cut = self.items[excess..]
            .iter()
            .position(|item| {
                matches!(
                    item.body,
                    Body::Prompt {
                        inserted: false,
                        ..
                    }
                )
            })
            .map_or(excess, |n| excess + n);
        self.items.drain(..cut);
        self.limited = true;
        let first = self.items.first().map_or(self.next, |item| item.id);
        self.calls.retain(|_, id| *id >= first);
    }

    pub(super) fn prompt(
        &mut self,
        at: Option<i64>,
        text: &str,
        mut pictures: Vec<Picture>,
        inserted: bool,
    ) {
        self.sent += 1;
        self.moved(at);
        pictures.truncate(MAX_COUNT);
        self.held += weigh(&pictures);
        self.push(
            at,
            Body::Prompt {
                text: clean(text, MAX_TEXT),
                pictures,
                inserted,
            },
        );
        if !inserted {
            self.progress = Progress::Sent;
            self.turn_start = at;
            self.turn_speed = Speed::default();
            self.speed_anchor = at;
            self.last_out_msg = None;
            // 上一份已经全部做完，新的一轮不再挂着它。
            if self.tasks.iter().all(|task| task.state == State::Done) {
                self.tasks.clear();
            }
        }
    }

    /// 图片写在提问后面的单独一行，`place` 在正文里找出它的位置；找不到就不是这句带的。
    pub(super) fn attach(&mut self, picture: Picture, place: impl Fn(&str) -> Option<String>) {
        let Some(item) = self
            .items
            .iter_mut()
            .rev()
            .find(|item| matches!(item.body, Body::Prompt { .. }))
        else {
            return;
        };
        let Body::Prompt { text, pictures, .. } = &item.body else {
            return;
        };
        let Some(mention) = place(text).filter(|_| pictures.len() < MAX_COUNT) else {
            return;
        };
        self.held += picture.weight();
        if let Body::Prompt { text, pictures, .. } = &mut Arc::make_mut(item).body {
            pictures.push(Picture { mention, ..picture });
            // 几张图写进记录的先后不固定，按正文里的顺序排。
            pictures.sort_by_key(|picture| text.find(&picture.mention));
        }
    }

    /// 留着的图片内容超过 `limit` 时，从最早的开始放掉。
    fn release(&mut self, limit: usize) {
        if self.held <= limit {
            return;
        }
        // 裁掉的旧条目也算在里面，先重新数一遍。
        self.held = self
            .items
            .iter()
            .map(|item| pictures(&item.body))
            .map(weigh)
            .sum();
        for item in &mut self.items {
            if self.held <= limit {
                return;
            }
            let weight = weigh(pictures(&item.body));
            if weight == 0 {
                continue;
            }
            self.held = self.held.saturating_sub(weight);
            let pictures = match &mut Arc::make_mut(item).body {
                Body::Prompt { pictures, .. } => pictures,
                Body::Step(step) => &mut step.pictures,
                _ => continue,
            };
            for picture in pictures.iter_mut().filter(|p| p.weight() > 0) {
                picture.origin = Origin::Gone;
            }
        }
    }

    pub(super) fn task(&mut self, id: String, text: Option<&str>, status: Option<&str>) {
        if status == Some("deleted") {
            self.tasks.retain(|task| task.id != id);
            return;
        }
        let text = text.map(|s| clean(s, 200)).filter(|s| !s.is_empty());
        if let Some(task) = self.tasks.iter_mut().find(|task| task.id == id) {
            if let Some(status) = status {
                task.state = state(status);
            }
            if let Some(text) = text {
                task.text = text;
            }
        } else if let Some(text) = text
            && self.tasks.len() < 64
        {
            self.tasks.push(Task {
                id,
                text,
                state: state(status.unwrap_or_default()),
            });
        }
    }

    /// 清单类工具的参数里就有整份内容或单项的变化。
    pub(super) fn planned(&mut self, name: &str, input: &Value) {
        let list = match name {
            "TodoWrite" => task_list(&input["todos"], &["content", "subject"]),
            "update_plan" => task_list(&input["plan"], &["step", "title"]),
            "TaskUpdate" => {
                if let Some(id) = task_id(&input["taskId"]) {
                    self.task(id, input["subject"].as_str(), input["status"].as_str());
                }
                None
            }
            _ => None,
        };
        if let Some(list) = list {
            self.tasks = list;
        }
    }

    /// 这一轮在这一刻有了进展。
    pub(super) fn moved(&mut self, at: Option<i64>) {
        self.active = self.active.max(at);
        if let (Some(start), Some(now)) = (self.turn_start, at)
            && now >= start
        {
            self.last_turn_ms = Some((now - start).clamp(0, 86_400_000) as u64);
        }
    }

    /// 记录一次真实模型输出 token（同一消息多次落盘时按 `msg_key` 差值去重）。
    pub(super) fn note_output(&mut self, at: Option<i64>, msg_key: Option<&str>, output_tokens: u64) {
        if output_tokens == 0 {
            return;
        }
        let delta = match msg_key.filter(|k| !k.is_empty()) {
            Some(key) => match &mut self.last_out_msg {
                Some((prev_key, prev_out)) if prev_key == key => {
                    let diff = output_tokens.saturating_sub(*prev_out);
                    *prev_out = (*prev_out).max(output_tokens);
                    diff
                }
                slot => {
                    *slot = Some((key.to_owned(), output_tokens));
                    output_tokens
                }
            },
            None => output_tokens,
        };
        if delta == 0 {
            return;
        }
        if let (Some(now), Some(anchor)) = (at, self.speed_anchor) {
            let elapsed = (now - anchor).clamp(0, 600_000) as u64;
            if elapsed > 0 {
                self.turn_speed.tokens = self.turn_speed.tokens.saturating_add(delta);
                self.turn_speed.ms = self.turn_speed.ms.saturating_add(elapsed);
                self.speed_anchor = Some(now);
                if self.turn_speed.tps().is_some() {
                    self.speed = Some(self.turn_speed);
                }
            }
        } else if let Some(now) = at {
            self.speed_anchor = Some(now);
        }
    }

    /// 按累计总输出（如 Codex `total_token_usage.output_tokens`）计算本次真实增量。
    pub(super) fn note_total_output(
        &mut self,
        at: Option<i64>,
        total_output: Option<u64>,
        last_output: Option<u64>,
    ) {
        let delta = match total_output {
            Some(total) => match self.last_total_out.replace(total) {
                Some(prev) => total.saturating_sub(prev),
                None => last_output.unwrap_or(0),
            },
            None => last_output.unwrap_or(0),
        };
        if delta > 0 {
            self.note_output(at, None, delta);
        }
    }

    pub(super) fn reply(&mut self, at: Option<i64>, text: &str, last: bool) {
        self.moved(at);
        let text = clean(text, MAX_TEXT);
        if text.is_empty() {
            return;
        }
        let blocks = markdown::parse(&text).into();
        let by = self.model.as_deref().map(|model| {
            let model = model_label(model);
            match self.effort.as_deref() {
                Some(effort) => format!("{model} · {effort}").into(),
                None => model.into(),
            }
        });
        self.push(
            at,
            Body::Reply {
                text,
                blocks,
                last,
                by,
            },
        );
        self.progress = if last {
            Progress::Idle
        } else {
            Progress::Working
        };
    }

    pub(super) fn thought(&mut self, at: Option<i64>, text: &str, ms: Option<i64>) {
        self.moved(at);
        self.progress = Progress::Thinking;
        let text = clean(text, 8 * 1024);
        // 默认不保存正文，只留时间；太短的不单独占一行。
        if text.is_empty() && ms.is_none_or(|ms| ms < 1000) {
            return;
        }
        if let Some(last) = self.items.last_mut()
            && let Body::Thought {
                text: old,
                ms: spent,
            } = &mut Arc::make_mut(last).body
        {
            if !text.is_empty() {
                if !old.is_empty() {
                    old.push_str("\n\n");
                }
                old.push_str(&text);
            }
            *spent = spent.zip(ms).map(|(a, b)| a + b).or(*spent).or(ms);
            return;
        }
        self.push(at, Body::Thought { text, ms });
    }

    pub(super) fn mark(&mut self, at: Option<i64>, tone: Tone, text: &str) {
        let text = clean(&plain(text), 2000);
        if text.is_empty() && !matches!(tone, Tone::Compact | Tone::Stopped) {
            return;
        }
        // 连续重试只留最新一次；一次压缩会写几种记录。
        if let Some(last) = self.items.last_mut()
            && matches!(last.body, Body::Mark(old, _) if old == tone && matches!(tone, Tone::Retry | Tone::Compact))
        {
            let last = Arc::make_mut(last);
            last.at = at;
            last.body = Body::Mark(tone, text);
            return;
        }
        self.push(at, Body::Mark(tone, text));
    }

    pub(super) fn local(&mut self, at: Option<i64>, text: &str) {
        self.sent += 1;
        self.push(
            at,
            Body::Command {
                text: clean(text, 2000),
                output: String::new(),
            },
        );
    }

    pub(super) fn output(&mut self, at: Option<i64>, text: &str) {
        let (text, _) = tail(text);
        if text.is_empty() {
            return;
        }
        if let Some(last) = self.items.last_mut()
            && matches!(&last.body, Body::Command { output, .. } if output.is_empty())
            && let Body::Command { output, .. } = &mut Arc::make_mut(last).body
        {
            *output = text;
            return;
        }
        self.push(
            at,
            Body::Command {
                text: String::new(),
                output: text,
            },
        );
    }

    pub(super) fn call(&mut self, at: Option<i64>, id: &str, step: Step) {
        self.moved(at);
        self.progress = Progress::Working;
        if !id.is_empty()
            && let Some(old) = self.step_mut(id)
        {
            // 命令回执有时先于调用落盘，仍是同一步。
            if old.label.is_empty() {
                old.label = step.label;
            }
            if old.command.is_empty() {
                old.command = step.command;
            }
            return;
        }
        let key = self.push(at, Body::Step(step));
        if !id.is_empty() {
            self.calls.insert(id.to_owned(), key);
        }
    }

    pub(super) fn step_mut(&mut self, id: &str) -> Option<&mut Step> {
        let key = *self.calls.get(id)?;
        let index = self.items.binary_search_by_key(&key, |item| item.id).ok()?;
        match &mut Arc::make_mut(&mut self.items[index]).body {
            Body::Step(step) => Some(step),
            _ => None,
        }
    }

    pub(super) fn returned(&mut self, at: Option<i64>, id: &str, apply: impl FnOnce(&mut Step)) {
        self.moved(at);
        self.progress = Progress::Working;
        if let Some(now) = at {
            self.speed_anchor = Some(now);
        }
        if let Some(step) = self.step_mut(id) {
            step.returned = true;
            step.end = step.end.or(at);
            apply(step);
            step.pictures.truncate(MAX_COUNT);
            let weight = weigh(&step.pictures);
            self.held += weight;
        }
    }

    /// 一轮结束时把最后一段回复标成答复；旧版记录没有阶段字段。
    pub(super) fn settle(&mut self) {
        self.progress = Progress::Idle;
        for item in self.items.iter_mut().rev() {
            match &item.body {
                Body::Reply { last: false, .. } => {
                    if let Body::Reply { last, .. } = &mut Arc::make_mut(item).body {
                        *last = true;
                    }
                    return;
                }
                Body::Mark(..) => {}
                _ => return,
            }
        }
    }

    pub(crate) fn conflicted(&self) -> bool {
        self.conflict
    }

    /// `session` 为已核对的会话 ID；记录里出现别的主会话就停止显示。
    pub(crate) fn read(&mut self, tool: Tool, session: &str, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            self.limited |= !line.trim_ascii().is_empty();
            return;
        };
        if let Some(cli) = super::adapter(tool) {
            cli.record(self, session, &row);
        }
    }

    /// 只写在完成事件里的一步，补上调用再记结果。
    pub(super) fn completed(
        &mut self,
        at: Option<i64>,
        id: &str,
        step: Step,
        apply: impl FnOnce(&mut Step),
    ) {
        if id.is_empty() {
            return;
        }
        if !self.calls.contains_key(id) {
            // 外层脚本让位给它执行的第一条命令，不显示成两步。
            let outer = self.script.take();
            if let Some(outer) = outer
                && let Some(slot) = self.step_mut(&outer)
            {
                *slot = step;
                slot.inner = true;
                let key = self.calls[&outer];
                self.calls.insert(id.to_owned(), key);
            } else {
                self.call(at, id, step);
            }
        }
        self.returned(at, id, apply);
    }
}

#[cfg(test)]
mod tests;
