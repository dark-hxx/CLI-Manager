//! Pi 会话日志：条目按 parentId 组成树，新版额外记录完整的系统提示词与工具定义。

use super::*;

#[derive(Default)]
struct Entry {
    parent: Option<usize>,
    contributions: Vec<Contribution>,
    // 本条目起生效的系统提示词与工具定义；每次记录都是全量。
    system: Option<Vec<Contribution>>,
    // 压缩条目：保留内容的首条 id。
    first_kept: Option<String>,
    // context_edit 移除的目标条目 id。
    removed: Option<String>,
}

struct PiRequest {
    parent: Option<usize>,
    has_system: bool,
    usage: RequestUsage,
}

#[derive(Default)]
pub(super) struct PiLog {
    session_id: Option<String>,
    entries: Vec<Entry>,
    index: HashMap<String, usize>,
    read_paths: HashMap<String, String>,
    system_recorded: bool,
    requests: Vec<PiRequest>,
}

// 归类系统记录：项目上下文与 Skills 单列，其余段落都属于系统提示词。
fn system_contributions(message: &Value) -> Vec<Contribution> {
    let mut out: Vec<_> = message
        .get("sections")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, text)| {
            let (kind, label) = match name.as_str() {
                "project_context" => (Kind::Memory, text_label("AGENTS.md")),
                "skills" => (Kind::Skills, Label::Key("skillListing")),
                _ => (Kind::System, Label::Key("systemPrompt")),
            };
            Contribution::new(kind, label, estimate_value(Some(text)))
        })
        .collect();
    if out.is_empty() {
        out.push(Contribution::new(Kind::System, Label::Key("systemPrompt"), estimate_value(message.get("content"))));
    }
    out.extend(array_at(message, "toolsAdded").iter().filter_map(tool_definition));
    out.retain(|contribution| contribution.tokens > 0.0);
    out
}

// 归类用户侧内容块；字符串正文等同于单个文本块。
fn content_contributions(content: Option<&Value>, key: &'static str) -> Vec<Contribution> {
    let Some(Value::Array(blocks)) = content else {
        return vec![Contribution::conversation(key, estimate_value(content))];
    };
    blocks
        .iter()
        .map(|block| match text_at(block, "type") {
            Some("image") => Contribution::conversation("images", IMAGE_TOKENS),
            _ => Contribution::conversation(key, estimate_value(block.get("text"))),
        })
        .collect()
}

impl ContextLog for PiLog {
    // 收录一条会话条目；不发送给模型的条目只保留父子关系。
    fn push_record(&mut self, record: &Value) {
        let kind = text_at(record, "type").unwrap_or_default();
        if kind == "session" {
            self.session_id = text_at(record, "id").map(str::to_string);
            return;
        }
        let Some(id) = text_at(record, "id") else { return };
        let parent = text_at(record, "parentId").and_then(|parent| self.index.get(parent).copied());
        let mut entry = Entry { parent, ..Entry::default() };
        match kind {
            "message" => {
                if let Some(message) = record.get("message") {
                    self.push_message(record, message, &mut entry);
                }
            }
            "custom_message" => {
                let tokens = tool_result_tokens(record.get("content"));
                entry.contributions.push(Contribution::new(Kind::System, Label::Key("hookContext"), tokens));
            }
            "compaction" => {
                entry.contributions.push(Contribution::conversation("summary", estimate_value(record.get("summary"))));
                entry.first_kept = Some(text_at(record, "firstKeptEntryId").unwrap_or_default().to_string());
                entry.system = record.get("systemMessage").map(system_contributions).filter(|system| !system.is_empty());
            }
            "branch_summary" => {
                entry.contributions.push(Contribution::conversation("summary", estimate_value(record.get("summary"))));
            }
            "context_edit" if record.get("replacement").is_none_or(Value::is_null) => {
                entry.removed = text_at(record, "targetId").map(str::to_string);
            }
            _ => {}
        }
        self.system_recorded |= entry.system.is_some();
        self.index.insert(id.to_string(), self.entries.len());
        self.entries.push(entry);
    }

    fn compose(&self) -> HistoryContextComposition {
        let Some(request) = self.requests.last() else {
            return HistoryContextComposition::empty("noRequest", self.session_id.clone());
        };
        // 升级 Pi 后才开始记录工具定义，校准点必须取同一阶段的请求。
        let candidates = self.requests.iter().filter(|candidate| candidate.has_system == request.has_system);
        let calibration = pick_calibration(candidates.map(|candidate| (candidate.usage.total, self.estimate_request(candidate).0)));
        let (totals, tools_recorded) = self.estimate_request(request);
        compose_request(self.session_id.clone(), &request.usage, totals, calibration.as_ref(), tools_recorded)
    }
}

impl PiLog {
    // 收录消息正文；助手消息带有效用量时登记为一次请求。
    fn push_message(&mut self, record: &Value, message: &Value, entry: &mut Entry) {
        let content = message.get("content");
        match text_at(message, "role").unwrap_or_default() {
            "system" => entry.system = Some(system_contributions(message)).filter(|system| !system.is_empty()),
            "user" => entry.contributions = content_contributions(content, "user"),
            "assistant" => {
                self.push_request(record, message, entry.parent);
                for block in array_at(message, "content") {
                    entry.contributions.push(match text_at(block, "type").unwrap_or_default() {
                        "text" => Contribution::conversation("assistant", estimate_value(block.get("text"))),
                        "thinking" => {
                            let tokens = thinking_tokens(block.get("thinking"), text_at(block, "thinkingSignature"));
                            Contribution::conversation("thinking", tokens)
                        }
                        "toolCall" => {
                            let name = text_at(block, "name").unwrap_or_default();
                            let arguments = block.get("arguments");
                            let path = arguments.and_then(|arguments| text_at(arguments, "path"));
                            if let (Some(id), Some(path), "read") = (text_at(block, "id"), path, name) {
                                self.read_paths.insert(id.to_string(), path.to_string());
                            }
                            tool_call(name, arguments)
                        }
                        _ => continue,
                    });
                }
            }
            "toolResult" => {
                let file = text_at(message, "toolCallId").and_then(|id| self.read_paths.get(id));
                let tokens = tool_result_tokens(content);
                entry.contributions.push(tool_result(text_at(message, "toolName"), file.map(String::as_str), tokens));
            }
            "bashExecution" => {
                let tokens = estimate_value(message.get("command")) + estimate_value(message.get("output"));
                entry.contributions.push(tool_result(Some("bash"), None, tokens));
            }
            _ => {}
        }
    }

    // 登记请求；中断或出错的回复用量为零，不代表一次有效请求。
    fn push_request(&mut self, record: &Value, message: &Value, parent: Option<usize>) {
        let usage = |key: &str| message.pointer(&format!("/usage/{key}")).and_then(Value::as_u64).unwrap_or(0);
        let total = usage("input") + usage("cacheRead") + usage("cacheWrite");
        if total == 0 {
            return;
        }
        self.requests.push(PiRequest {
            parent,
            has_system: self.system_recorded,
            usage: RequestUsage {
                model: text_at(message, "model").map(str::to_string),
                total,
                at: text_at(record, "timestamp").map(str::to_string),
            },
        });
    }

    // 沿父链汇总请求内容：遇到最近的压缩后只保留摘要与保留段，系统记录取最近一份。
    fn estimate_request(&self, request: &PiRequest) -> (Totals, bool) {
        let mut totals = Totals::new();
        let mut removed: Vec<usize> = Vec::new();
        let mut system = None;
        let mut first_kept = None;
        let mut collecting = true;
        let mut next = request.parent;
        while let Some(position) = next {
            let entry = &self.entries[position];
            next = entry.parent;
            system = system.or(entry.system.as_ref());
            if !collecting {
                // 压缩不影响系统记录，仍需向上查找。
                if system.is_some() {
                    break;
                }
                continue;
            }
            removed.extend(entry.removed.as_ref().and_then(|id| self.index.get(id)));
            match (&entry.first_kept, first_kept) {
                (Some(kept), None) => {
                    add_all(&mut totals, &entry.contributions);
                    first_kept = self.index.get(kept).copied();
                    collecting = first_kept.is_some();
                    continue;
                }
                // 保留段内更早的压缩摘要已并入新摘要。
                (Some(_), Some(_)) => {}
                (None, _) if !removed.contains(&position) => add_all(&mut totals, &entry.contributions),
                _ => {}
            }
            collecting = first_kept != Some(position);
        }
        if let Some(system) = system {
            add_all(&mut totals, system);
        }
        let tools_recorded = totals.contains_key(&Kind::Tools) || totals.contains_key(&Kind::Mcp);
        (totals, tools_recorded)
    }
}
