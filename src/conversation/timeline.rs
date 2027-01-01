//! 把条目分成界面上的行。做完的一轮只留答复，过程收成一行；没有答复的保持原顺序。
use crate::cli::{
    log::{Body, Item, Tone},
    step::{Action, Step},
};
use std::{
    ops::Range,
    sync::{Arc, LazyLock},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    /// 单个条目：提问、旁白、思考、本地命令、提示。
    One(usize),
    /// 连着的工具步骤。
    Steps(Range<usize>),
    /// 已完成的一轮：答复与收起的过程。
    Turn { process: Range<usize>, reply: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Row {
    /// 首个条目的编号。裁掉旧内容或追加新内容后，展开状态仍对得上。
    pub(super) key: u64,
    pub(super) shape: Shape,
}

fn step(item: &Item) -> bool {
    matches!(item.body, Body::Step(_))
}

fn opens(item: &Item) -> bool {
    matches!(
        item.body,
        Body::Prompt {
            inserted: false,
            ..
        }
    )
}

fn inserted(item: &Item) -> bool {
    matches!(item.body, Body::Prompt { inserted: true, .. })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Part {
    /// 一段工作过程（不含中途插话）。
    Process(Range<usize>),
    /// 工作途中插入的一句。
    Inserted(usize),
}

/// 把一轮的过程按工作途中插入的消息切开，插话本身不被收起。
pub(super) fn parts(items: &[Arc<Item>], process: Range<usize>) -> Vec<Part> {
    let end = process.end.min(items.len());
    let mut start = process.start.min(end);
    let mut out = Vec::new();
    for index in start..end {
        if inserted(&items[index]) {
            if start < index {
                out.push(Part::Process(start..index));
            }
            out.push(Part::Inserted(index));
            start = index + 1;
        }
    }
    if start < end {
        out.push(Part::Process(start..end));
    }
    out
}

/// 分段过程在 `Fold::Turn` 里的键：末段与无插话整轮沿用 `reply_key`，前段用首条条目的全局编号。
pub(super) fn segment_key(
    items: &[Arc<Item>],
    seg: &Range<usize>,
    process_end: usize,
    reply_key: u64,
) -> u64 {
    if seg.end == process_end {
        reply_key
    } else {
        items.get(seg.start).map_or(reply_key, |item| item.id)
    }
}

/// 过程里的一段：连续步骤合并，其余逐条。
pub(super) fn split(items: &[Arc<Item>], range: Range<usize>) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut start = range.start;
    while start < range.end {
        let mut end = start + 1;
        if step(&items[start]) {
            while end < range.end && step(&items[end]) {
                end += 1;
            }
        }
        rows.push(Row {
            key: items[start].id,
            shape: if step(&items[start]) {
                Shape::Steps(start..end)
            } else {
                Shape::One(start)
            },
        });
        start = end;
    }
    rows
}

pub(super) fn rows(items: &[Arc<Item>]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut process = 0;
    for (index, item) in items.iter().enumerate() {
        if opens(item) {
            rows.extend(split(items, process..index));
            rows.push(Row {
                key: item.id,
                shape: Shape::One(index),
            });
            process = index + 1;
        } else if matches!(item.body, Body::Reply { last: true, .. }) {
            rows.push(Row {
                key: item.id,
                shape: Shape::Turn {
                    process: process..index,
                    reply: index,
                },
            });
            process = index + 1;
        }
    }
    rows.extend(split(items, process..items.len()));
    rows
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Summary {
    /// 按首次出现的顺序，每类动作的次数。
    pub(super) actions: Vec<(Action, usize)>,
    pub(super) added: usize,
    pub(super) removed: usize,
    pub(super) failed: usize,
}

pub(super) fn steps(
    items: &[Arc<Item>],
    range: Range<usize>,
) -> impl Iterator<Item = (&Item, &Step)> {
    items
        .get(range)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| match &item.body {
            Body::Step(step) => Some((item.as_ref(), step)),
            _ => None,
        })
}

pub(super) fn summary(items: &[Arc<Item>], range: Range<usize>) -> Summary {
    let mut out = Summary::default();
    for (_, step) in steps(items, range) {
        match out.actions.iter_mut().find(|(a, _)| *a == step.action) {
            Some((_, count)) => *count += 1,
            None => out.actions.push((step.action, 1)),
        }
        if let Some(diff) = &step.diff {
            out.added += diff.added;
            out.removed += diff.removed;
        }
        out.failed += usize::from(step.failed);
    }
    out
}

/// 一轮从提问到答复的毫秒数。
pub(super) fn spent(items: &[Arc<Item>], process: &Range<usize>, reply: usize) -> Option<i64> {
    let start = process
        .start
        .checked_sub(1)
        .and_then(|i| items.get(i))
        .filter(|item| opens(item))
        .or_else(|| items.get(process.start))?
        .at?;
    let end = items.get(reply)?.at?;
    (end >= start).then_some(end - start)
}

fn range_end(items: &[Arc<Item>], range: Range<usize>) -> Option<i64> {
    items
        .get(range)?
        .iter()
        .flat_map(|item| {
            let step_end = match &item.body {
                Body::Step(step) => step.end,
                _ => None,
            };
            [item.at, step_end]
        })
        .flatten()
        .max()
}

/// 分段过程从开始到下一个节点（插话或最终答复）的毫秒数。
pub(super) fn segment_spent(
    items: &[Arc<Item>],
    process: &Range<usize>,
    seg: &Range<usize>,
    reply: usize,
) -> Option<i64> {
    if seg.start == process.start && seg.end == process.end {
        return spent(items, process, reply);
    }
    let start = if seg.start == process.start {
        process
            .start
            .checked_sub(1)
            .and_then(|i| items.get(i))
            .filter(|item| opens(item))
            .or_else(|| items.get(seg.start))?
            .at?
    } else {
        let prev_inserted = items.get(seg.start - 1).and_then(|item| item.at);
        let prev_work = range_end(items, process.start..seg.start - 1);
        prev_work
            .into_iter()
            .chain(prev_inserted)
            .max()
            .or_else(|| items.get(seg.start).and_then(|item| item.at))?
    };
    let end = if seg.end == process.end {
        items.get(reply)?.at?
    } else {
        let cur_work = range_end(items, seg.clone());
        let next_inserted = items.get(seg.end).and_then(|item| item.at);
        cur_work.into_iter().chain(next_inserted).max()?
    };
    (end >= start).then_some(end - start)
}

/// 一次提问。右侧刻度与「定位提问」都用它找到所在的行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Round {
    pub(super) row: usize,
    pub(super) item: usize,
}

pub(super) fn rounds(items: &[Arc<Item>], rows: &[Row]) -> Vec<Round> {
    rows.iter()
        .enumerate()
        .filter_map(|(row, entry)| match entry.shape {
            Shape::One(item) if opens(&items[item]) => Some(Round { row, item }),
            _ => None,
        })
        .collect()
}

/// 一轮的成果：改了哪些文件，测试过没过。
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Outcome {
    /// 路径、增、删，按首次改动的顺序。
    pub(super) files: Vec<(String, usize, usize)>,
    /// 命令与是否通过。同一条命令只看最后一次。
    pub(super) tests: Vec<(String, bool)>,
}

fn tests(command: &str) -> bool {
    static TEST: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?:^|[;&|(\s/])(?:cargo\s+(?:nextest|test)|(?:npm|pnpm|yarn|bun)\s+(?:run\s+)?test|npx\s+(?:vitest|jest)|vitest|jest|pytest|go\s+test|dotnet\s+test|flutter\s+test|ctest|mvnw?(?:\s+\S+)*\s+(?:test|verify)|gradlew?(?:\s+\S+)*\s+test)\b",
        )
        .expect("test command pattern")
    });
    TEST.is_match(command)
}

pub(super) fn outcome(items: &[Arc<Item>], range: Range<usize>) -> Outcome {
    let mut out = Outcome::default();
    for (_, step) in steps(items, range) {
        if step.action == Action::Edit && !step.failed && !step.label.is_empty() {
            let (added, removed) = step.diff.as_ref().map_or((0, 0), |d| (d.added, d.removed));
            match out.files.iter_mut().find(|(path, ..)| *path == step.label) {
                Some(file) => {
                    file.1 += added;
                    file.2 += removed;
                }
                None => out.files.push((step.label.clone(), added, removed)),
            }
        } else if step.action == Action::Command && step.returned && tests(&step.command) {
            let command = step.command.lines().next().unwrap_or_default().to_owned();
            out.tests.retain(|(old, _)| *old != command);
            out.tests.push((command, !step.failed));
        }
    }
    out
}

/// 一轮里工具占用的毫秒数，同时进行的不重复计算。
pub(super) fn tools_spent(items: &[Arc<Item>], range: Range<usize>) -> i64 {
    let mut spans: Vec<_> = steps(items, range)
        .filter_map(|(item, step)| item.at.zip(step.end))
        .filter(|(start, end)| end > start)
        .collect();
    spans.sort_unstable();
    let (mut total, mut reached) = (0, i64::MIN);
    for (start, end) in spans {
        if end > reached {
            total += end - start.max(reached);
            reached = end;
        }
    }
    total
}

/// 过程收起后仍要看得见的提示。
pub(super) fn notable(item: &Item) -> bool {
    matches!(
        &item.body,
        Body::Mark(Tone::Compact | Tone::Error | Tone::Notice, _)
    )
}

/// 把步骤再按同类相邻分组。
pub(super) fn groups(items: &[Arc<Item>], range: Range<usize>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    let kind = |index: usize| match &items[index].body {
        Body::Step(step) => Some((
            step.action,
            (step.action == Action::Other).then_some(step.name.as_str()),
        )),
        _ => None,
    };
    for index in range {
        match out.last_mut() {
            Some(last) if kind(last.start) == kind(index) => last.end = index + 1,
            _ => out.push(index..index + 1),
        }
    }
    out
}

pub(super) fn duration(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::log::Log;
    use crate::model::Tool;
    use serde_json::{Value, json};

    const ID: &str = "12345678-1234-1234-1234-123456789abc";

    pub(super) fn log(rows: &[Value]) -> Log {
        let mut log = Log::default();
        for row in rows {
            log.read(Tool::Claude, ID, row.to_string().as_bytes());
        }
        log
    }

    fn user(second: u32, text: &str) -> Value {
        json!({"type":"user","timestamp":format!("2026-12-28T01:00:{second:02}Z"),
            "message":{"role":"user","content":text}})
    }

    fn reply(second: u32, reason: &str, part: Value) -> Value {
        json!({"type":"assistant","timestamp":format!("2026-12-28T01:00:{second:02}Z"),
            "message":{"role":"assistant","model":"m","stop_reason":reason,"content":[part]}})
    }

    fn call(second: u32, id: &str, name: &str) -> Value {
        reply(
            second,
            "tool_use",
            json!({"type":"tool_use","id":id,"name":name,"input":{"command":"ls","file_path":"a"}}),
        )
    }

    fn shapes(log: &Log) -> Vec<Shape> {
        rows(&log.items).into_iter().map(|row| row.shape).collect()
    }

    #[test]
    fn finished_turns_fold_and_open_turns_stay_in_order() {
        let mut input = vec![
            user(0, "修一下"),
            reply(2, "tool_use", json!({"type":"text","text":"先看看"})),
            call(3, "a", "Bash"),
            call(4, "b", "Read"),
            reply(9, "end_turn", json!({"type":"text","text":"好了"})),
            user(20, "再来"),
            call(22, "c", "Edit"),
        ];
        let first = log(&input);
        assert_eq!(
            shapes(&first),
            [
                Shape::One(0),
                Shape::Turn {
                    process: 1..4,
                    reply: 4
                },
                Shape::One(5),
                Shape::Steps(6..7),
            ]
        );
        assert_eq!(spent(&first.items, &(1..4), 4), Some(9000));
        let total = summary(&first.items, 1..4);
        assert_eq!(total.actions, [(Action::Command, 1), (Action::Read, 1)]);
        let keys: Vec<_> = rows(&first.items).iter().map(|row| row.key).collect();
        input.push(call(23, "d", "Edit"));
        let second = log(&input);
        assert_eq!(shapes(&second)[3], Shape::Steps(6..8));
        let after: Vec<_> = rows(&second.items).iter().map(|row| row.key).collect();
        assert_eq!(keys, after);
    }

    #[test]
    fn a_new_question_after_an_unanswered_turn_keeps_its_steps_visible() {
        let log = log(&[
            user(0, "一"),
            call(1, "a", "Bash"),
            user(2, "[Request interrupted by user]"),
            user(3, "二"),
        ]);
        assert_eq!(
            shapes(&log),
            [
                Shape::One(0),
                Shape::Steps(1..2),
                Shape::One(2),
                Shape::One(3)
            ]
        );
    }

    #[test]
    fn neighbours_of_one_kind_share_a_group() {
        let log = log(&[
            call(0, "a", "Bash"),
            call(1, "b", "Bash"),
            call(2, "c", "mcp__x__one"),
            call(3, "d", "mcp__x__two"),
            call(4, "e", "mcp__x__two"),
        ]);
        assert_eq!(groups(&log.items, 0..5), [0..2, 2..3, 3..5]);
    }

    #[test]
    fn an_outcome_lists_files_once_and_the_last_test_result() {
        let done = |second: u32, id: &str, failed: bool, lines: &[&str]| {
            json!({"type":"user","timestamp":format!("2026-12-28T01:00:{second:02}Z"),
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,
                    "is_error":failed,"content":"x"}]},
                "toolUseResult":{"structuredPatch":[{"oldStart":1,"newStart":1,"lines":lines}]}})
        };
        let run = |second: u32, id: &str, command: &str| {
            reply(
                second,
                "tool_use",
                json!({"type":"tool_use","id":id,"name":"Bash","input":{"command":command}}),
            )
        };
        let log = log(&[
            user(0, "改"),
            call(1, "e1", "Edit"),
            done(3, "e1", false, &["-a", "+b"]),
            call(2, "e2", "Edit"),
            done(5, "e2", false, &["+c"]),
            run(6, "t1", "cd x && cargo test foo"),
            done(8, "t1", true, &[]),
            run(9, "t2", "cd x && cargo test foo"),
            done(10, "t2", false, &[]),
            run(11, "t3", "cargo testify"),
            done(12, "t3", false, &[]),
        ]);
        let end = log.items.len();
        let outcome = outcome(&log.items, 1..end);
        assert_eq!(outcome.files, [("a".to_owned(), 2, 1)]);
        assert_eq!(outcome.tests, [("cd x && cargo test foo".to_owned(), true)]);
        // 1–3 与 2–5 秒重叠，只算 4 秒。
        assert_eq!(tools_spent(&log.items, 1..end), 8000);
        let rounds = rounds(&log.items, &rows(&log.items));
        assert_eq!(rounds, [Round { row: 0, item: 0 }]);
    }

    #[test]
    fn durations_read_like_a_clock() {
        assert_eq!(duration(400), "0s");
        assert_eq!(duration(72_500), "1m 12s");
        assert_eq!(duration(3_780_000), "1h 03m");
    }

    #[test]
    fn inserted_prompts_split_turn_processes_without_losing_steps_or_time() {
        let queued = |second: u32, text: &str| {
            json!({"type":"attachment","sessionId":ID,
                "timestamp":format!("2026-12-28T01:00:{second:02}Z"),
                "attachment":{"type":"queued_command","commandMode":"prompt",
                    "origin":{"kind":"human"},"prompt":text}})
        };
        let done = |second: u32, id: &str| {
            json!({"type":"user","sessionId":ID,
                "timestamp":format!("2026-12-28T01:00:{second:02}Z"),
                "message":{"role":"user","content":[{"type":"tool_result","tool_use_id":id,"content":"ok"}]}})
        };
        let thought = |second: u32, text: &str| {
            reply(
                second,
                "tool_use",
                json!({"type":"thinking","thinking":text}),
            )
        };
        // 复现真实日志顺序：工具在 01:00:15 才返回，但用户在 01:00:10 已按回车插话入队。
        let log = log(&[
            user(0, "卸载"),
            thought(2, "先检查"),
            call(3, "b1", "Bash"),
            done(15, "b1"),
            queued(10, "你删错了"),
            thought(18, "重新核对"),
            reply(22, "end_turn", json!({"type":"text","text":"对不起"})),
        ]);
        let row_list = rows(&log.items);
        assert_eq!(
            row_list.iter().map(|r| &r.shape).collect::<Vec<_>>(),
            [
                &Shape::One(0),
                &Shape::Turn {
                    process: 1..5,
                    reply: 5
                }
            ]
        );
        let (process, reply_ix, reply_key) = match &row_list[1].shape {
            Shape::Turn { process, reply } => (process.clone(), *reply, row_list[1].key),
            _ => unreachable!(),
        };
        let segs = parts(&log.items, process.clone());
        assert_eq!(
            segs,
            [Part::Process(1..3), Part::Inserted(3), Part::Process(4..5)]
        );
        let k1 = segment_key(&log.items, &(1..3), process.end, reply_key);
        let k2 = segment_key(&log.items, &(4..5), process.end, reply_key);
        assert_ne!(k1, k2);
        assert_eq!(k1, log.items[1].id);
        assert_eq!(k2, reply_key);
        assert_eq!(
            segment_spent(&log.items, &process, &(1..3), reply_ix),
            Some(15_000)
        );
        assert_eq!(
            segment_spent(&log.items, &process, &(4..5), reply_ix),
            Some(7_000)
        );
        assert_eq!(spent(&log.items, &process, reply_ix), Some(15_000 + 7_000));
    }

    #[test]
    fn edge_cases_in_turn_parts_never_emit_empty_process_segments() {
        let queued = |second: u32, text: &str| {
            json!({"type":"attachment","sessionId":ID,
                "timestamp":format!("2026-12-28T01:00:{second:02}Z"),
                "attachment":{"type":"queued_command","commandMode":"prompt",
                    "origin":{"kind":"human"},"prompt":text}})
        };
        let log = log(&[
            user(0, "开始"),
            queued(1, "第一句插话"),
            queued(2, "第二句插话"),
            call(4, "b1", "Bash"),
            queued(6, "末尾插话"),
            reply(9, "end_turn", json!({"type":"text","text":"完成"})),
        ]);
        let segs = parts(&log.items, 1..5);
        assert_eq!(
            segs,
            [
                Part::Inserted(1),
                Part::Inserted(2),
                Part::Process(3..4),
                Part::Inserted(4),
            ]
        );
        assert!(parts(&log.items, 1..1).is_empty());
        assert_eq!(segment_spent(&log.items, &(1..5), &(3..4), 5), Some(4_000));
    }
}
