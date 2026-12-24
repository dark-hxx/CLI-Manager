//! OpenCode 会话：消息与内容块存于 SQLite，不记录系统提示词与工具定义。

use super::linear::LinearHistory;
use super::*;
use super::super::opencode::{open_opencode_database, opencode_model, opencode_usage_tokens, timestamp_millis_to_rfc3339};
use sqlx::Row;

// 工具输出被裁剪后，发送给模型的是一句固定提示。
const PRUNED_OUTPUT_TOKENS: f64 = 10.0;

// 只读加载单个会话的消息与内容块，计算最近一次请求的构成。
pub(super) async fn load(db_path: &Path, session_id: &str) -> Result<HistoryContextComposition, String> {
    let mut conn = open_opencode_database(db_path).await?;
    let mut parts: HashMap<String, Vec<Value>> = HashMap::new();
    let part_rows = sqlx::query("SELECT message_id, data FROM part WHERE session_id = ?1 ORDER BY time_created ASC, id ASC")
        .bind(session_id)
        .fetch_all(&mut conn)
        .await
        .map_err(|err| err.to_string())?;
    for row in part_rows {
        let message_id: String = row.try_get("message_id").map_err(|err| err.to_string())?;
        let data: String = row.try_get("data").map_err(|err| err.to_string())?;
        if let Ok(part) = serde_json::from_str(&data) {
            parts.entry(message_id).or_default().push(part);
        }
    }
    let message_rows = sqlx::query("SELECT id, data FROM message WHERE session_id = ?1 ORDER BY time_created ASC, id ASC")
        .bind(session_id)
        .fetch_all(&mut conn)
        .await
        .map_err(|err| err.to_string())?;
    let mut history = LinearHistory::default();
    history.session_id = Some(session_id.to_string());
    for row in message_rows {
        let id: String = row.try_get("id").map_err(|err| err.to_string())?;
        let data: String = row.try_get("data").map_err(|err| err.to_string())?;
        if let Ok(message) = serde_json::from_str(&data) {
            push_message(&mut history, &message, parts.get(&id).map_or(&[], Vec::as_slice));
        }
    }
    Ok(history.compose())
}

// 助手消息先登记请求再收录自身内容；压缩摘要完成后替换之前的历史。
fn push_message(history: &mut LinearHistory, message: &Value, parts: &[Value]) {
    let is_assistant = text_at(message, "role") == Some("assistant");
    if is_assistant {
        let tokens = opencode_usage_tokens(message);
        let total = tokens.input_tokens + tokens.cache_read_tokens + tokens.cache_creation_tokens;
        if total > 0 {
            let created = message.pointer("/time/created").and_then(Value::as_i64);
            let usage = RequestUsage {
                model: opencode_model(message),
                total,
                at: created.and_then(timestamp_millis_to_rfc3339),
            };
            history.record_request(usage, history.len(), true);
        }
    }
    let is_summary = message.get("summary").and_then(Value::as_bool) == Some(true);
    if is_assistant && is_summary && message.get("finish").is_some() {
        let tokens = parts.iter().map(|part| estimate_value(part.get("text"))).sum();
        history.replace(vec![Contribution::conversation("summary", tokens)]);
        return;
    }
    for part in parts {
        push_part(history, part, if is_assistant { "assistant" } else { "user" });
    }
}

// 归类一个内容块；步骤边界、快照等不发送给模型。
fn push_part(history: &mut LinearHistory, part: &Value, text_key: &'static str) {
    match text_at(part, "type").unwrap_or_default() {
        "text" if part.get("ignored").and_then(Value::as_bool) != Some(true) => {
            history.push(Contribution::conversation(text_key, estimate_value(part.get("text"))));
        }
        "reasoning" => {
            history.push(Contribution::conversation("thinking", estimate_value(part.get("text"))));
        }
        // 文本附件会另存为正文块，这里只计图片与 PDF。
        "file" if text_at(part, "mime").is_some_and(|mime| mime.starts_with("image/") || mime == "application/pdf") => {
            history.push(Contribution::conversation("images", IMAGE_TOKENS));
        }
        "tool" => {
            let name = text_at(part, "tool").unwrap_or_default();
            let state = part.get("state").unwrap_or(&Value::Null);
            let input = state.get("input");
            history.push(tool_call(name, input));
            let pruned = state.pointer("/time/compacted").is_some_and(|value| !value.is_null());
            let tokens = if pruned {
                PRUNED_OUTPUT_TOKENS
            } else {
                estimate_value(state.get("output").or_else(|| state.get("error")))
            };
            let file = input.and_then(|input| text_at(input, "filePath")).filter(|_| name == "read");
            history.push(tool_result(Some(name), file, tokens));
        }
        _ => {}
    }
}
