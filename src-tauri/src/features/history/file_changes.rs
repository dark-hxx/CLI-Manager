use super::{
    cline_api_message_values, cline_ui_timestamps, collect_tool_events_from_value,
    copilot_message_from_event, extract_content, extract_timestamp, grok_event_timestamp,
    grok_tool_call_id, grok_tool_input, grok_tool_name, grok_tool_output, grok_tool_status,
    grok_update_value, json_content_text, kimi, looks_like_cline_session_file,
    looks_like_copilot_events_file, looks_like_grok_updates_file, looks_like_patch,
    looks_like_pi_session_file, make_tool_event, mark_tool_event_seen, parse_message,
    scan_pi_tool_events, scan_session_inner, update_tool_event_output, HistoryFileChangeOperation,
    HistoryFileChangeSummary, HistoryMessage, HistoryToolEvent, SessionStatsScan,
    SessionSummaryScan, READ_BUF_CAPACITY,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{BufRead, BufReader};
use std::path::Path;

/// 仅需 summary + stats 的调用方（list / stats 聚合）使用，不收集消息体。
// 调用统一扫描器获取摘要与统计，不返回消息正文列表。
pub(super) fn scan_session_combined(path: &Path) -> (SessionSummaryScan, SessionStatsScan) {
    let (summary, stats, _) = scan_session_inner(path, false);
    (summary, stats)
}

/// detail 路径使用：单遍同时取得 summary、stats 与完整消息列表，避免二次读取与解析。
// 调用统一扫描器同时返回摘要、统计与消息列表。
pub(super) fn scan_session_detail(
    path: &Path,
) -> (SessionSummaryScan, SessionStatsScan, Vec<HistoryMessage>) {
    scan_session_inner(path, true)
}

// 按来源分派工具诊断扫描，普通 JSONL 将事件关联到可解析消息索引。
pub(super) fn scan_tool_events(path: &Path) -> Vec<HistoryToolEvent> {
    super::tool_observations::merge_tool_events(scan_native_tool_events(path))
}

fn scan_native_tool_events(path: &Path) -> Vec<HistoryToolEvent> {
    if looks_like_grok_updates_file(path) {
        return scan_grok_tool_events(path);
    }
    if kimi::looks_like_kimi_main_wire(path) {
        return kimi::scan_kimi_tool_events(path);
    }
    if looks_like_pi_session_file(path) {
        return scan_pi_tool_events(path);
    }
    if looks_like_cline_session_file(path) {
        return scan_cline_tool_events(path);
    }
    if !super::is_jsonl(path) {
        return super::native_tool_records::scan_json_tool_records(path);
    }
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    let mut message_index = 0usize;
    let mut seen_call_ids: HashSet<String> = HashSet::new();
    let copilot_events = looks_like_copilot_events_file(path);
    let mut has_completed_tool_items = false;

    for line in BufReader::with_capacity(READ_BUF_CAPACITY, file)
        .lines()
        .map_while(Result::ok)
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        has_completed_tool_items |=
            super::native_tool_records::codex_tool_item(&value).is_some_and(|tool| tool.completed);

        let current_message_index = if (copilot_events
            && copilot_message_from_event(&value, message_index).is_some())
            || (!copilot_events && parse_message(&value).is_some())
        {
            let index = Some(message_index);
            message_index += 1;
            index
        } else {
            None
        };

        collect_tool_events_from_value(
            &value,
            current_message_index,
            &mut seen_call_ids,
            &mut events,
        );
    }
    if has_completed_tool_items {
        drop_covered_inferred_events(&mut events);
    }
    events
}

// Codex 有 item_completed 真实执行记录时，编排脚本里同名工具与 MCP 的静态推断调用点只是重复；
// 仅保留没有原生执行记录的推断项（如 write_stdin）。
fn drop_covered_inferred_events(events: &mut Vec<HistoryToolEvent>) {
    use super::tool_observations::is_inferred;
    let observed: HashSet<String> = events
        .iter()
        .filter(|event| !is_inferred(event))
        .map(|event| event.name.clone())
        .collect();
    events.retain(|event| {
        !is_inferred(event)
            || !(event.category.starts_with("mcp") || observed.contains(&event.name))
    });
}

// 扫描 Grok 工具生命周期记录，按调用 ID 去重并回填结果状态。
pub(super) fn scan_grok_tool_events(path: &Path) -> Vec<HistoryToolEvent> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut events = Vec::new();
    let mut seen_call_ids = HashSet::new();
    for line in BufReader::with_capacity(READ_BUF_CAPACITY, file)
        .lines()
        .map_while(Result::ok)
    {
        let Ok(value) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        let Some(update) = grok_update_value(&value) else {
            continue;
        };
        let tag = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or_default();
        match tag {
            "tool_call" => {
                let Some(name) = grok_tool_name(update) else {
                    continue;
                };
                let call_id = grok_tool_call_id(update);
                if mark_tool_event_seen(call_id.as_deref(), &mut seen_call_ids) {
                    events.push(make_tool_event(
                        call_id,
                        &name,
                        None,
                        grok_event_timestamp(&value, update),
                        Some("started"),
                        None,
                        grok_tool_input(update),
                        None,
                        super::tool_observations::mcp_server(update),
                    ));
                }
            }
            "tool_call_update" => {
                let call_id = grok_tool_call_id(update);
                let output = grok_tool_output(update);
                let status = grok_tool_status(update);
                if let Some(name) = grok_tool_name(update) {
                    if mark_tool_event_seen(call_id.as_deref(), &mut seen_call_ids) {
                        events.push(make_tool_event(
                            call_id,
                            &name,
                            None,
                            grok_event_timestamp(&value, update),
                            status.as_deref(),
                            None,
                            grok_tool_input(update),
                            output,
                            super::tool_observations::mcp_server(update),
                        ));
                    } else {
                        update_tool_event_output(&mut events, call_id.as_deref(), output, status);
                    }
                } else {
                    update_tool_event_output(&mut events, call_id.as_deref(), output, status);
                }
            }
            _ => {}
        }
    }
    events
}

// 解析 Cline API 消息工具事件并补 UI 时间与结果正文。
pub(super) fn scan_cline_tool_events(path: &Path) -> Vec<HistoryToolEvent> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };

    let timestamps = cline_ui_timestamps(path);
    let mut events = Vec::new();
    let mut seen_call_ids = HashSet::new();
    let mut message_index = 0usize;

    for (index, entry) in cline_api_message_values(&value).into_iter().enumerate() {
        let current_message_index = if parse_message(entry).is_some() {
            let current = Some(message_index);
            message_index += 1;
            current
        } else {
            None
        };
        let mut wrapped = json!({ "message": entry });
        if wrapped.get("timestamp").is_none() {
            if let Some(timestamp) = timestamps.get(index).cloned().flatten() {
                wrapped["timestamp"] = Value::String(timestamp);
            }
        }
        collect_tool_events_from_value(
            &wrapped,
            current_message_index,
            &mut seen_call_ids,
            &mut events,
        );
        update_cline_tool_results(entry, &mut events);
    }

    events
}

// 将 Cline tool_result 内容按调用 ID 回填到既有事件并标记完成。
pub(super) fn update_cline_tool_results(entry: &Value, events: &mut [HistoryToolEvent]) {
    let Some(blocks) = entry.get("content").and_then(Value::as_array) else {
        return;
    };
    for block in blocks {
        if block.get("type").and_then(Value::as_str) != Some("tool_result") {
            continue;
        }
        let call_id = block
            .get("tool_use_id")
            .or_else(|| block.get("toolUseId"))
            .or_else(|| block.get("id"))
            .and_then(Value::as_str);
        update_tool_event_output(
            events,
            call_id,
            block.get("content").and_then(json_content_text),
            Some(super::tool_observations::result_status(block).to_string()),
        );
    }
}

// 扫描 JSONL 工具输入与补丁操作，按消息和操作组关联后汇总文件变更。
pub(super) fn scan_file_changes(path: &Path) -> Vec<HistoryFileChangeSummary> {
    if looks_like_cline_session_file(path) {
        return scan_cline_file_changes(path);
    }
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut operations = Vec::new();
    let mut message_index = 0usize;
    let mut operation_group_index = 0usize;
    let mut seen_call_ids: HashSet<String> = HashSet::new();

    for line in BufReader::with_capacity(READ_BUF_CAPACITY, file)
        .lines()
        .map_while(Result::ok)
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let current_message_index = if parse_message(&value).is_some() {
            let index = Some(message_index);
            message_index += 1;
            index
        } else {
            None
        };

        let timestamp = extract_timestamp(&value);
        let extracted = collect_file_changes_from_value(
            &value,
            current_message_index,
            Some(operation_group_index),
            timestamp,
            &mut seen_call_ids,
        );
        if extracted.is_empty() {
            continue;
        }
        operations.extend(extracted);
        operation_group_index += 1;
    }

    summarize_file_change_operations(operations)
}

/// detail 路径使用：工具事件与文件变更同时需要时合并为单遍扫描。
/// 普通 JSONL（非 Copilot/Grok/Kimi/Pi/Cline）两者的行遍历与消息下标口径完全一致，
/// 可共用一次读取与 JSON 解析；其余来源回退到各自的专用扫描器。
pub(super) fn scan_tool_events_and_file_changes(
    path: &Path,
) -> (Vec<HistoryToolEvent>, Vec<HistoryFileChangeSummary>) {
    if let Some((events, file_changes)) = scan_plain_jsonl_tool_events_and_file_changes(path) {
        return (super::tool_observations::merge_tool_events(events), file_changes);
    }
    (scan_tool_events(path), scan_file_changes(path))
}

// 与 scan_native_tool_events 的通用 JSONL 分支、scan_file_changes 的主循环逐行等价。
fn scan_plain_jsonl_tool_events_and_file_changes(
    path: &Path,
) -> Option<(Vec<HistoryToolEvent>, Vec<HistoryFileChangeSummary>)> {
    if looks_like_grok_updates_file(path)
        || kimi::looks_like_kimi_main_wire(path)
        || looks_like_pi_session_file(path)
        || looks_like_cline_session_file(path)
        || !super::is_jsonl(path)
        || looks_like_copilot_events_file(path)
    {
        return None;
    }
    let Ok(file) = File::open(path) else {
        return Some((Vec::new(), Vec::new()));
    };
    let mut events = Vec::new();
    let mut tool_seen_call_ids: HashSet<String> = HashSet::new();
    let mut has_completed_tool_items = false;
    let mut operations = Vec::new();
    let mut file_seen_call_ids: HashSet<String> = HashSet::new();
    let mut operation_group_index = 0usize;
    let mut message_index = 0usize;

    for line in BufReader::with_capacity(READ_BUF_CAPACITY, file)
        .lines()
        .map_while(Result::ok)
    {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        has_completed_tool_items |=
            super::native_tool_records::codex_tool_item(&value).is_some_and(|tool| tool.completed);

        let current_message_index = if parse_message(&value).is_some() {
            let index = Some(message_index);
            message_index += 1;
            index
        } else {
            None
        };

        collect_tool_events_from_value(
            &value,
            current_message_index,
            &mut tool_seen_call_ids,
            &mut events,
        );

        let extracted = collect_file_changes_from_value(
            &value,
            current_message_index,
            Some(operation_group_index),
            extract_timestamp(&value),
            &mut file_seen_call_ids,
        );
        if !extracted.is_empty() {
            operations.extend(extracted);
            operation_group_index += 1;
        }
    }
    if has_completed_tool_items {
        drop_covered_inferred_events(&mut events);
    }
    Some((events, summarize_file_change_operations(operations)))
}

// 从 Cline API 消息提取编辑操作并按文件汇总。
pub(super) fn scan_cline_file_changes(path: &Path) -> Vec<HistoryFileChangeSummary> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&raw) else {
        return Vec::new();
    };
    let mut operations = Vec::new();
    let mut seen_call_ids = HashSet::new();
    let mut operation_group_index = 0usize;

    for (message_index, entry) in cline_api_message_values(&value).into_iter().enumerate() {
        let wrapped = json!({ "message": entry });
        let extracted = collect_file_changes_from_value(
            &wrapped,
            Some(message_index),
            Some(operation_group_index),
            extract_timestamp(entry),
            &mut seen_call_ids,
        );
        if extracted.is_empty() {
            continue;
        }
        operations.extend(extracted);
        operation_group_index += 1;
    }

    summarize_file_change_operations(operations)
}

// 按调用 ID 去重提取 Claude、Codex 工具编辑输入及文件快照补丁。
pub(super) fn collect_file_changes_from_value(
    value: &Value,
    message_index: Option<usize>,
    operation_group_index: Option<usize>,
    timestamp: Option<String>,
    seen_call_ids: &mut HashSet<String>,
) -> Vec<HistoryFileChangeOperation> {
    let mut operations = Vec::new();

    if let Some(blocks) = value
        .get("message")
        .and_then(|message| message.get("content"))
        .and_then(Value::as_array)
    {
        for block in blocks {
            if block.get("type").and_then(Value::as_str) != Some("tool_use") {
                continue;
            }
            let tool_name = block
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            if let Some(call_id) = block
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|call_id| !call_id.is_empty())
            {
                if !seen_call_ids.insert(call_id.to_string()) {
                    continue;
                }
            }
            if let Some(input) = block.get("input") {
                operations.extend(extract_file_changes_from_input_value(
                    tool_name,
                    input,
                    "tool_input",
                    message_index,
                    operation_group_index,
                    timestamp.clone(),
                ));
            }
        }
    }

    if let Some(payload) = value.get("payload") {
        let payload_type = payload.get("type").and_then(Value::as_str);
        if matches!(
            payload_type,
            Some("function_call") | Some("custom_tool_call")
        ) {
            let tool_name = payload
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            if let Some(call_id) = payload
                .get("call_id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|call_id| !call_id.is_empty())
            {
                if !seen_call_ids.insert(call_id.to_string()) {
                    return operations;
                }
            }
            if let Some(input) = payload.get("input") {
                operations.extend(extract_file_changes_from_input_value(
                    tool_name,
                    input,
                    "tool_input",
                    message_index,
                    operation_group_index,
                    timestamp.clone(),
                ));
            }
            if let Some(arguments) = payload.get("arguments").and_then(Value::as_str) {
                operations.extend(extract_file_changes_from_arguments(
                    tool_name,
                    arguments,
                    message_index,
                    operation_group_index,
                    timestamp.clone(),
                ));
            }
        }
    }

    if value.get("type").and_then(Value::as_str) == Some("file-history-snapshot") {
        if let Some(content) = extract_content(value) {
            operations.extend(build_patch_file_change_operations(
                &content,
                None,
                message_index,
                operation_group_index,
                timestamp,
                "patch",
            ));
        }
    }

    operations
}

// 先将参数解析为 JSON 编辑输入，未命中时尝试直接补丁文本。
pub(super) fn extract_file_changes_from_arguments(
    tool_name: Option<&str>,
    arguments: &str,
    message_index: Option<usize>,
    operation_group_index: Option<usize>,
    timestamp: Option<String>,
) -> Vec<HistoryFileChangeOperation> {
    let mut operations = Vec::new();
    if let Ok(parsed) = serde_json::from_str::<Value>(arguments) {
        operations.extend(extract_file_changes_from_input_value(
            tool_name,
            &parsed,
            "tool_input",
            message_index,
            operation_group_index,
            timestamp.clone(),
        ));
    }
    if operations.is_empty() && looks_like_patch(arguments) {
        operations.extend(build_patch_file_change_operations(
            arguments,
            tool_name,
            message_index,
            operation_group_index,
            timestamp,
            "patch",
        ));
    }
    operations
}

// 解析文件路径与文本编辑数组，缺失编辑操作时尝试字符串或字段补丁。
pub(super) fn extract_file_changes_from_input_value(
    tool_name: Option<&str>,
    input: &Value,
    source: &str,
    message_index: Option<usize>,
    operation_group_index: Option<usize>,
    timestamp: Option<String>,
) -> Vec<HistoryFileChangeOperation> {
    let mut operations = Vec::new();

    if let Some(file_path) = extract_file_path_from_value(input) {
        if let Some(edits) = input.get("edits").and_then(Value::as_array) {
            for edit in edits {
                let old_text = extract_string_field(edit, &["old_string", "oldString"]);
                let new_text = extract_string_field(edit, &["new_string", "newString"]);
                if let Some(operation) = build_text_file_change_operation(
                    file_path.clone(),
                    tool_name.map(str::to_string),
                    old_text,
                    new_text,
                    message_index,
                    operation_group_index,
                    timestamp.clone(),
                    source,
                ) {
                    operations.push(operation);
                }
            }
        }

        let old_text = extract_string_field(input, &["old_string", "oldString"]);
        let new_text = extract_string_field(input, &["new_string", "newString"])
            .or_else(|| extract_string_field(input, &["content"]));
        if let Some(operation) = build_text_file_change_operation(
            file_path,
            tool_name.map(str::to_string),
            old_text,
            new_text,
            message_index,
            operation_group_index,
            timestamp.clone(),
            source,
        ) {
            operations.push(operation);
        }
    }

    if operations.is_empty() {
        if let Some(text) = input.as_str() {
            if looks_like_patch(text) {
                operations.extend(build_patch_file_change_operations(
                    text,
                    tool_name,
                    message_index,
                    operation_group_index,
                    timestamp,
                    "patch",
                ));
            }
        } else if let Some(command) = extract_string_field(input, &["command"]) {
            if looks_like_patch(&command) {
                operations.extend(build_patch_file_change_operations(
                    &command,
                    tool_name,
                    message_index,
                    operation_group_index,
                    timestamp,
                    "patch",
                ));
            }
        } else if let Some(patch) = extract_string_field(input, &["patch", "diff"]) {
            if looks_like_patch(&patch) {
                operations.extend(build_patch_file_change_operations(
                    &patch,
                    tool_name,
                    message_index,
                    operation_group_index,
                    timestamp,
                    "patch",
                ));
            }
        }
    }

    operations
}

// 存在任一新旧文本时构造编辑操作并计算行级增删数。
pub(super) fn build_text_file_change_operation(
    file_path: String,
    tool_name: Option<String>,
    old_text: Option<String>,
    new_text: Option<String>,
    message_index: Option<usize>,
    operation_group_index: Option<usize>,
    timestamp: Option<String>,
    source: &str,
) -> Option<HistoryFileChangeOperation> {
    if old_text.is_none() && new_text.is_none() {
        return None;
    }
    let (additions, deletions) = count_text_changes(old_text.as_deref(), new_text.as_deref());
    Some(HistoryFileChangeOperation {
        source: source.to_string(),
        tool_name,
        file_path,
        old_text,
        new_text,
        patch: None,
        additions,
        deletions,
        message_index,
        operation_group_index,
        timestamp,
    })
}

// 按文件拆分补丁并生成带增删计数与消息定位的变更操作。
pub(super) fn build_patch_file_change_operations(
    patch_text: &str,
    tool_name: Option<&str>,
    message_index: Option<usize>,
    operation_group_index: Option<usize>,
    timestamp: Option<String>,
    source: &str,
) -> Vec<HistoryFileChangeOperation> {
    split_patch_blocks(patch_text)
        .into_iter()
        .map(|patch| {
            let (additions, deletions) = count_patch_changes(&patch);
            HistoryFileChangeOperation {
                source: source.to_string(),
                tool_name: tool_name.map(str::to_string),
                file_path: extract_patch_file_path(&patch),
                old_text: None,
                new_text: None,
                patch: Some(patch),
                additions,
                deletions,
                message_index,
                operation_group_index,
                timestamp: timestamp.clone(),
            }
        })
        .collect()
}

// 按操作顺序分组文件，累计增删数并选取最新状态和定位信息。
pub(super) fn summarize_file_change_operations(
    mut operations: Vec<HistoryFileChangeOperation>,
) -> Vec<HistoryFileChangeSummary> {
    operations.sort_by(|left, right| {
        left.operation_group_index
            .cmp(&right.operation_group_index)
            .then(left.message_index.cmp(&right.message_index))
            .then(left.timestamp.cmp(&right.timestamp))
            .then(left.file_path.cmp(&right.file_path))
    });

    let mut grouped: BTreeMap<String, HistoryFileChangeSummary> = BTreeMap::new();
    for operation in operations {
        let file_path = operation.file_path.clone();
        let entry = grouped
            .entry(file_path.clone())
            .or_insert_with(|| HistoryFileChangeSummary {
                file_path: file_path.clone(),
                status: derive_file_change_status(&operation),
                additions: 0,
                deletions: 0,
                latest_message_index: operation.message_index,
                latest_operation_group_index: operation.operation_group_index,
                latest_timestamp: operation.timestamp.clone(),
                operations: Vec::new(),
            });
        entry.additions = entry.additions.saturating_add(operation.additions);
        entry.deletions = entry.deletions.saturating_add(operation.deletions);
        if is_newer_file_change(
            operation.operation_group_index,
            operation.message_index,
            operation.timestamp.as_deref(),
            entry.latest_operation_group_index,
            entry.latest_message_index,
            entry.latest_timestamp.as_deref(),
        ) {
            entry.status = derive_file_change_status(&operation);
            entry.latest_message_index = operation.message_index;
            entry.latest_operation_group_index = operation.operation_group_index;
            entry.latest_timestamp = operation.timestamp.clone();
        }
        entry.operations.push(operation);
    }

    let mut summaries = grouped.into_values().collect::<Vec<_>>();
    summaries.sort_by(|left, right| {
        right
            .latest_operation_group_index
            .cmp(&left.latest_operation_group_index)
            .then(right.latest_message_index.cmp(&left.latest_message_index))
            .then(right.latest_timestamp.cmp(&left.latest_timestamp))
            .then(left.file_path.cmp(&right.file_path))
    });
    summaries
}

// 依次按操作组、消息索引和时间字符串比较变更先后。
pub(super) fn is_newer_file_change(
    candidate_group_index: Option<usize>,
    candidate_message_index: Option<usize>,
    candidate_timestamp: Option<&str>,
    current_group_index: Option<usize>,
    current_message_index: Option<usize>,
    current_timestamp: Option<&str>,
) -> bool {
    candidate_group_index
        .cmp(&current_group_index)
        .then(candidate_message_index.cmp(&current_message_index))
        .then(candidate_timestamp.cmp(&current_timestamp))
        .is_gt()
}

// 优先从补丁头判断新增或删除，否则依据新旧文本是否为空推断状态。
pub(super) fn derive_file_change_status(operation: &HistoryFileChangeOperation) -> String {
    if let Some(patch) = &operation.patch {
        for line in patch.lines() {
            if line.starts_with("*** Add File: ") || line.starts_with("new file mode ") {
                return "A".to_string();
            }
            if line.starts_with("*** Delete File: ") || line.starts_with("deleted file mode ") {
                return "D".to_string();
            }
            if let Some(path) = line.strip_prefix("--- ") {
                if path.trim() == "/dev/null" {
                    return "A".to_string();
                }
            }
            if let Some(path) = line.strip_prefix("+++ ") {
                if path.trim() == "/dev/null" {
                    return "D".to_string();
                }
            }
        }
    }

    match (
        operation.old_text.as_deref().map(|text| !text.is_empty()),
        operation.new_text.as_deref().map(|text| !text.is_empty()),
    ) {
        (Some(false), Some(true)) | (None, Some(true)) => "A".to_string(),
        (Some(true), Some(false)) | (Some(true), None) => "D".to_string(),
        _ => "M".to_string(),
    }
}

// 从兼容路径字段读取字符串并排除空白路径。
pub(super) fn extract_file_path_from_value(value: &Value) -> Option<String> {
    extract_string_field(
        value,
        &["file_path", "filePath", "path", "target_file", "targetFile"],
    )
    .map(|path| path.trim().to_string())
    .filter(|path| !path.is_empty())
}

// 取首个存在的候选字段，仅在其为字符串时返回内容。
pub(super) fn extract_string_field(value: &Value, keys: &[&str]) -> Option<String> {
    let object = value.as_object()?;
    keys.iter()
        .find_map(|key| object.get(*key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

// 统计加减号开头的补丁行，排除三加号和三减号文件头。
pub(super) fn count_patch_changes(patch: &str) -> (u64, u64) {
    let mut additions = 0u64;
    let mut deletions = 0u64;
    for line in patch.lines() {
        if line.starts_with('+') && !line.starts_with("+++") {
            additions += 1;
        }
        if line.starts_with('-') && !line.starts_with("---") {
            deletions += 1;
        }
    }
    (additions, deletions)
}

// 使用有界行数乘积的最长公共子序列计算增删，大文本回退全部替换计数。
pub(super) fn count_text_changes(old_text: Option<&str>, new_text: Option<&str>) -> (u64, u64) {
    let old_text = old_text.unwrap_or_default();
    let new_text = new_text.unwrap_or_default();
    if old_text == new_text {
        return (0, 0);
    }
    if old_text.is_empty() {
        return (count_text_lines(new_text), 0);
    }
    if new_text.is_empty() {
        return (0, count_text_lines(old_text));
    }

    let old_lines = old_text.lines().collect::<Vec<_>>();
    let new_lines = new_text.lines().collect::<Vec<_>>();
    if old_lines.len().saturating_mul(new_lines.len()) > 40_000 {
        return (new_lines.len() as u64, old_lines.len() as u64);
    }

    let mut previous = vec![0usize; new_lines.len() + 1];
    let mut current = vec![0usize; new_lines.len() + 1];
    for old_line in &old_lines {
        for (index, new_line) in new_lines.iter().enumerate() {
            current[index + 1] = if old_line == new_line {
                previous[index] + 1
            } else {
                previous[index + 1].max(current[index])
            };
        }
        std::mem::swap(&mut previous, &mut current);
        current.fill(0);
    }

    let lcs = previous[new_lines.len()];
    (
        new_lines.len().saturating_sub(lcs) as u64,
        old_lines.len().saturating_sub(lcs) as u64,
    )
}

// 返回非空文本的行数，空文本为零。
pub(super) fn count_text_lines(text: &str) -> u64 {
    if text.is_empty() {
        0
    } else {
        text.lines().count() as u64
    }
}

// 解码可识别的嵌入补丁后按格式拆文件块，未拆分的补丁保留整体。
pub(super) fn split_patch_blocks(content: &str) -> Vec<String> {
    let decoded = decode_embedded_apply_patch(content);
    let content = decoded.as_deref().unwrap_or(content);

    if content.contains("*** Begin Patch") || content.contains("*** Update File: ") {
        let apply_blocks = split_apply_patch_blocks(content);
        if !apply_blocks.is_empty() {
            return apply_blocks;
        }
    }

    if content.contains("diff --git ") {
        let unified_blocks = split_unified_diff_blocks(content);
        if !unified_blocks.is_empty() {
            return unified_blocks;
        }
    }

    if looks_like_patch(content) {
        return vec![content.trim().to_string()];
    }

    Vec::new()
}

// 截取完整 Begin/End Patch 区间并解码常见反斜杠转义。
pub(super) fn decode_embedded_apply_patch(content: &str) -> Option<String> {
    let start = content.find("*** Begin Patch")?;
    let patch = &content[start..];
    let end = patch.find("*** End Patch")? + "*** End Patch".len();
    let encoded = &patch[..end];
    if !encoded.contains("\\n") && !encoded.contains("\\r") {
        return None;
    }

    let mut decoded = String::with_capacity(encoded.len());
    let mut chars = encoded.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            decoded.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => decoded.push('\n'),
            Some('r') => decoded.push('\r'),
            Some('t') => decoded.push('\t'),
            Some('\\') => decoded.push('\\'),
            Some('"') => decoded.push('"'),
            Some(other) => {
                decoded.push('\\');
                decoded.push(other);
            }
            None => decoded.push('\\'),
        }
    }
    Some(decoded)
}

// 按 Update、Add 或 Delete File 头拆分 Codex 补丁并忽略全局起止标记。
pub(super) fn split_apply_patch_blocks(content: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current = Vec::new();

    for line in content.lines() {
        let is_file_header = line.starts_with("*** Update File: ")
            || line.starts_with("*** Add File: ")
            || line.starts_with("*** Delete File: ");
        if is_file_header && !current.is_empty() {
            let block = current.join("\n").trim().to_string();
            if !block.is_empty() {
                blocks.push(block);
            }
            current.clear();
        }
        if line.starts_with("*** Begin Patch") || line.starts_with("*** End Patch") {
            continue;
        }
        if is_file_header || !current.is_empty() {
            current.push(line.to_string());
        }
    }

    if !current.is_empty() {
        let block = current.join("\n").trim().to_string();
        if !block.is_empty() {
            blocks.push(block);
        }
    }

    blocks
}

// 按 diff --git 文件头拆分统一差异块。
pub(super) fn split_unified_diff_blocks(content: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current = Vec::new();

    for line in content.lines() {
        if line.starts_with("diff --git ") && !current.is_empty() {
            let block = current.join("\n").trim().to_string();
            if !block.is_empty() {
                blocks.push(block);
            }
            current.clear();
        }
        if line.starts_with("diff --git ") || !current.is_empty() {
            current.push(line.to_string());
        }
    }

    if !current.is_empty() {
        let block = current.join("\n").trim().to_string();
        if !block.is_empty() {
            blocks.push(block);
        }
    }

    blocks
}

// 从 Codex 或统一 diff 头提取目标路径，未识别时回退 unknown-file。
pub(super) fn extract_patch_file_path(patch: &str) -> String {
    for line in patch.lines() {
        if let Some(path) = line.strip_prefix("*** Update File: ") {
            return path.trim().to_string();
        }
        if let Some(path) = line.strip_prefix("*** Add File: ") {
            return path.trim().to_string();
        }
        if let Some(path) = line.strip_prefix("*** Delete File: ") {
            return path.trim().to_string();
        }
        if let Some(path) = line.strip_prefix("diff --git a/") {
            if let Some((_, right)) = path.split_once(" b/") {
                return right.trim().to_string();
            }
        }
        if let Some(path) = line.strip_prefix("+++ ") {
            let normalized = path.trim().trim_start_matches("b/").trim();
            if !normalized.is_empty() && normalized != "/dev/null" {
                return normalized.to_string();
            }
        }
    }
    "unknown-file".to_string()
}
