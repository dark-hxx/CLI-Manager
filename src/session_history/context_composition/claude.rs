//! Claude Code 日志：消息按 uuid 父链组成树，工具定义来自 prompt_snapshot 附件。

use super::*;

#[derive(Default)]
struct Node {
    parent: Option<String>,
    message_id: Option<String>,
    tool_calls: Vec<String>,
    boundary: Option<Vec<String>>,
    contributions: Vec<Contribution>,
}

struct RequestRecord {
    node: usize,
    parent: Option<String>,
    model: String,
    total: u64,
}

#[derive(Default)]
struct ToolSnapshot {
    node: usize,
    contributions: Vec<Contribution>,
}

struct ToolCall {
    name: String,
    target: Option<String>,
}

#[derive(Default)]
pub(super) struct ClaudeLog {
    nodes: Vec<Node>,
    index: HashMap<String, usize>,
    by_message: HashMap<String, Vec<usize>>,
    tool_results: HashMap<String, Vec<usize>>,
    tool_calls: HashMap<String, ToolCall>,
    // 保留段首节点序号 -> (边界节点序号, 改接的父节点)。
    relinks: HashMap<usize, Vec<(usize, String)>>,
    systems: Vec<ToolSnapshot>,
    tools: Vec<ToolSnapshot>,
    requests: Vec<RequestRecord>,
}

// 说明块使用原始服务器名，工具名使用规范化名称；统一后才能归到同一项。
fn normalize_server(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

// 按原生附件类型归类；Hook 执行记录等不会发送给模型的附件返回空。
fn attachment_contributions(attachment: &Value) -> Vec<Contribution> {
    let mut out = Vec::new();
    let mut push = |kind, label, tokens: f64| {
        if tokens > 0.0 {
            out.push(Contribution {
                kind,
                label,
                tokens,
            });
        }
    };
    let path = ["displayPath", "path", "filename", "planFilePath"]
        .iter()
        .find_map(|key| text_at(attachment, key));
    match text_at(attachment, "type").unwrap_or_default() {
        "skill_listing" => push(
            Kind::Skills,
            Label::Key("skillListing"),
            estimate_value(attachment.get("content")),
        ),
        "dynamic_skill" => push(
            Kind::Skills,
            Label::Key("skillListing"),
            estimate_value(attachment.get("content")),
        ),
        "invoked_skills" => {
            for skill in array_at(attachment, "skills") {
                push(
                    Kind::Skills,
                    text_label(text_at(skill, "name").unwrap_or("skill")),
                    estimate_value(skill.get("content")),
                );
            }
        }
        "instructions" => {
            for file in array_at(attachment, "files") {
                push(
                    Kind::Memory,
                    text_label(text_at(file, "path").unwrap_or("CLAUDE.md")),
                    estimate_value(file.get("content")),
                );
            }
        }
        "nested_memory" => push(
            Kind::Memory,
            text_label(path.unwrap_or("CLAUDE.md")),
            estimate_value(attachment.pointer("/content/content")),
        ),
        "mcp_instructions_delta" => {
            let names = array_at(attachment, "addedNames");
            for (position, block) in array_at(attachment, "addedBlocks").iter().enumerate() {
                let name = names.get(position).and_then(Value::as_str).unwrap_or("mcp");
                push(
                    Kind::Mcp,
                    text_label(&normalize_server(name)),
                    estimate_value(Some(block)),
                );
            }
        }
        "agent_listing_delta" => push(
            Kind::System,
            Label::Key("agents"),
            estimate_value(attachment.get("addedLines")),
        ),
        "environment" | "model" | "session_context" | "date" | "plan_mode" | "task_status" => {
            push(
                Kind::System,
                Label::Key("environment"),
                estimate(&attachment.to_string()),
            );
        }
        "hook_additional_context" => push(
            Kind::System,
            Label::Key("hookContext"),
            estimate_value(attachment.get("content")),
        ),
        "queued_command" => push(
            Kind::Conversation,
            Label::Key("user"),
            estimate_value(attachment.get("prompt")),
        ),
        "file"
        | "directory"
        | "edited_text_file"
        | "compact_file_reference"
        | "plan_file_reference" => {
            let content = attachment.get("content");
            let tokens = match content {
                Some(value) if text_at(value, "type") == Some("image") => IMAGE_TOKENS,
                Some(value @ Value::Object(_)) => estimate_value(value.pointer("/file/content")),
                Some(value) => estimate_value(Some(value)),
                None => estimate_value(
                    attachment
                        .get("snippet")
                        .or_else(|| attachment.get("planContent")),
                ),
            };
            push(
                Kind::Files,
                path.map_or(Label::Key("otherFiles"), text_label),
                tokens,
            );
        }
        _ => {}
    }
    out
}

impl ContextLog for ClaudeLog {
    // 收录一条主线程记录；子代理记录与没有 uuid 的 API 影子记录会重复计数，直接忽略。
    fn push_record(&mut self, record: &Value) {
        let Some(uuid) = text_at(record, "uuid") else {
            return;
        };
        if record.get("isSidechain").and_then(Value::as_bool) == Some(true)
            || self.index.contains_key(uuid)
        {
            return;
        }
        let position = self.nodes.len();
        let mut node = Node {
            parent: text_at(record, "parentUuid").map(str::to_string),
            ..Node::default()
        };
        match text_at(record, "type").unwrap_or_default() {
            "attachment" => {
                if let Some(attachment) = record.get("attachment") {
                    self.push_snapshot(position, attachment);
                    node.contributions = attachment_contributions(attachment);
                }
            }
            "assistant" => self.push_assistant(position, record, &mut node),
            "user" => self.push_user(position, record, &mut node),
            "system" if text_at(record, "subtype") == Some("compact_boundary") => {
                self.push_boundary(position, record, &mut node);
            }
            _ => {}
        }
        self.index.insert(uuid.to_string(), position);
        self.nodes.push(node);
    }

    // 计算最近一次请求的构成，保证各分类之和等于真实总量。
    fn compose(&self) -> Option<Composition> {
        let request = self.requests.last()?;
        Some(compose_request(
            request.total,
            self.estimate_request(request),
            self.calibration(&request.model).as_ref(),
            !self.tools.is_empty(),
        ))
    }
}

impl ClaudeLog {
    // 系统提示词与工具定义单独保存：快照写在首个回复之后，不在请求的父链上。
    fn push_snapshot(&mut self, node: usize, attachment: &Value) {
        if text_at(attachment, "type") != Some("prompt_snapshot") {
            return;
        }
        let system: f64 = array_at(attachment, "systemPrompt")
            .iter()
            .map(|part| estimate_value(Some(part)))
            .sum();
        if system > 0.0 {
            let contributions = vec![Contribution {
                kind: Kind::System,
                label: Label::Key("systemPrompt"),
                tokens: system,
            }];
            self.systems.push(ToolSnapshot {
                node,
                contributions,
            });
        }
        let contributions: Vec<_> = array_at(attachment, "tools")
            .iter()
            .filter_map(tool_definition)
            .collect();
        if !contributions.is_empty() {
            self.tools.push(ToolSnapshot {
                node,
                contributions,
            });
        }
    }

    // 收录助手输出与工具调用；同一 message.id 的多行只登记一次请求。
    fn push_assistant(&mut self, position: usize, record: &Value, node: &mut Node) {
        let Some(message) = record.get("message") else {
            return;
        };
        let model = text_at(message, "model").unwrap_or_default();
        if model == "<synthetic>" {
            return;
        }
        for block in array_at(message, "content") {
            let (label, tokens) = match text_at(block, "type").unwrap_or_default() {
                "text" => ("assistant", estimate_value(block.get("text"))),
                "thinking" | "redacted_thinking" => {
                    let hidden = text_at(block, "signature").or_else(|| text_at(block, "data"));
                    ("thinking", thinking_tokens(block.get("thinking"), hidden))
                }
                "tool_use" => {
                    let name = text_at(block, "name").unwrap_or_default();
                    let input = block.get("input");
                    if let Some(id) = text_at(block, "id") {
                        let target = ["file_path", "notebook_path", "skill"]
                            .iter()
                            .find_map(|key| input.and_then(|value| text_at(value, key)))
                            .map(str::to_string);
                        self.tool_calls.insert(
                            id.to_string(),
                            ToolCall {
                                name: name.to_string(),
                                target,
                            },
                        );
                        node.tool_calls.push(id.to_string());
                    }
                    (
                        "toolCalls",
                        estimate(name) + estimate_value(input) + TOOL_CALL_OVERHEAD,
                    )
                }
                _ => continue,
            };
            node.contributions.push(Contribution {
                kind: Kind::Conversation,
                label: Label::Key(label),
                tokens,
            });
        }
        let Some(message_id) = text_at(message, "id") else {
            return;
        };
        node.message_id = Some(message_id.to_string());
        let lines = self.by_message.entry(message_id.to_string()).or_default();
        lines.push(position);
        let first_line = lines[0];
        let usage = |key: &str| {
            message
                .pointer(&format!("/usage/{key}"))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        let total = usage("input_tokens")
            + usage("cache_read_input_tokens")
            + usage("cache_creation_input_tokens");
        if total == 0 {
            return;
        }
        // 后续行可能带更完整的 usage，以最后一次为准。
        if let Some(last) = self
            .requests
            .last_mut()
            .filter(|request| request.node == first_line)
        {
            last.total = total;
            return;
        }
        let parent = if first_line == position {
            node.parent.clone()
        } else {
            self.nodes[first_line].parent.clone()
        };
        self.requests.push(RequestRecord {
            node: first_line,
            parent,
            model: model.to_string(),
            total,
        });
    }

    // 按来源工具区分文件内容、技能正文与普通工具结果，其余为会话内容。
    fn push_user(&mut self, position: usize, record: &Value, node: &mut Node) {
        let user_label = if record.get("isCompactSummary").and_then(Value::as_bool) == Some(true) {
            "summary"
        } else {
            "user"
        };
        let content = record.pointer("/message/content");
        let Some(Value::Array(blocks)) = content else {
            let tokens = estimate_value(content);
            node.contributions.push(Contribution {
                kind: Kind::Conversation,
                label: Label::Key(user_label),
                tokens,
            });
            return;
        };
        let source_call = text_at(record, "sourceToolUseID").and_then(|id| self.tool_calls.get(id));
        let skill = source_call.filter(|call| call.name == "Skill");
        for block in blocks {
            let (kind, label, tokens) = match text_at(block, "type").unwrap_or_default() {
                "tool_result" => {
                    let id = text_at(block, "tool_use_id").unwrap_or_default();
                    self.tool_results
                        .entry(id.to_string())
                        .or_default()
                        .push(position);
                    let tokens = tool_result_tokens(block.get("content"));
                    match self.tool_calls.get(id) {
                        Some(call) if matches!(call.name.as_str(), "Read" | "NotebookRead") => (
                            Kind::Files,
                            call.target
                                .as_deref()
                                .map_or(Label::Key("otherFiles"), text_label),
                            tokens,
                        ),
                        Some(call) => (Kind::ToolResults, text_label(&call.name), tokens),
                        None => (Kind::ToolResults, Label::Key("otherTools"), tokens),
                    }
                }
                "text" => {
                    let tokens = estimate_value(block.get("text"));
                    match skill {
                        Some(call) => (
                            Kind::Skills,
                            text_label(call.target.as_deref().unwrap_or("Skill")),
                            tokens,
                        ),
                        None => (Kind::Conversation, Label::Key(user_label), tokens),
                    }
                }
                "image" => (Kind::Conversation, Label::Key("images"), IMAGE_TOKENS),
                "document" => (Kind::Files, Label::Key("otherFiles"), IMAGE_TOKENS),
                _ => continue,
            };
            node.contributions.push(Contribution {
                kind,
                label,
                tokens,
            });
        }
    }

    // 登记压缩边界保留的消息，以及保留段首节点在压缩后的新父节点。
    fn push_boundary(&mut self, position: usize, record: &Value, node: &mut Node) {
        let metadata = record.get("compactMetadata").unwrap_or(&Value::Null);
        let preserved = metadata.get("preservedMessages").unwrap_or(&Value::Null);
        node.boundary = Some(
            array_at(preserved, "uuids")
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect(),
        );
        if let Some(segment) = metadata.get("preservedSegment") {
            let head = text_at(segment, "headUuid").and_then(|uuid| self.index.get(uuid));
            if let (Some(head), Some(anchor)) = (head, text_at(segment, "anchorUuid")) {
                self.relinks
                    .entry(*head)
                    .or_default()
                    .push((position, anchor.to_string()));
            }
        }
    }

    // 沿父链收集请求携带的节点；只看请求之前的记录，因此可复算早期请求。
    fn collect_prompt_nodes(&self, request: &RequestRecord) -> Vec<usize> {
        let mut visited = vec![false; request.node];
        let mut selected = Vec::new();
        let mut boundary: Option<&Vec<String>> = None;
        let mut pending: Vec<usize> = Vec::new();
        let resolve = |uuid: &str| self.index.get(uuid).copied();
        pending.extend(request.parent.as_deref().and_then(resolve));
        while let Some(position) = pending.pop() {
            if position >= request.node || std::mem::replace(&mut visited[position], true) {
                continue;
            }
            selected.push(position);
            let node = &self.nodes[position];
            if let Some(preserved) = &node.boundary {
                boundary = Some(preserved);
                continue;
            }
            pending.extend(self.parent_of(position, request.node).and_then(resolve));
            // 并行工具调用会拆成多行，父链只经过其中一行。
            if let Some(lines) = node
                .message_id
                .as_ref()
                .and_then(|id| self.by_message.get(id))
            {
                pending.extend(lines);
            }
            for call in &node.tool_calls {
                pending.extend(self.tool_results.get(call).into_iter().flatten());
            }
        }
        for uuid in boundary.into_iter().flatten() {
            if let Some(position) = resolve(uuid).filter(|position| *position < request.node)
                && !std::mem::replace(&mut visited[position], true)
            {
                selected.push(position);
            }
        }
        selected
    }

    // 返回节点在指定请求时刻的父节点；压缩改接只对边界之后的请求生效。
    fn parent_of(&self, position: usize, before: usize) -> Option<&str> {
        self.relinks
            .get(&position)
            .and_then(|links| links.iter().rev().find(|(boundary, _)| *boundary < before))
            .map(|(_, anchor)| anchor.as_str())
            .or(self.nodes[position].parent.as_deref())
    }

    // 汇总请求各分类的估算值，并计入当时生效的系统提示词与工具定义。
    fn estimate_request(&self, request: &RequestRecord) -> Totals {
        let mut totals = Totals::new();
        for position in self.collect_prompt_nodes(request) {
            add_all(&mut totals, &self.nodes[position].contributions);
        }
        for snapshots in [&self.systems, &self.tools] {
            if let Some(snapshot) = effective_snapshot(snapshots, request.node) {
                add_all(&mut totals, &snapshot.contributions);
            }
        }
        totals
    }

    // 从同模型的早期请求中选择校准点。
    fn calibration(&self, model: &str) -> Option<Calibration> {
        let candidates = self
            .requests
            .iter()
            .filter(|request| request.model == model);
        pick_calibration(candidates.map(|request| (request.total, self.estimate_request(request))))
    }
}

// 取请求之前最近的快照；首个请求的快照写在回复之后，因此回退到其后的第一份。
fn effective_snapshot(snapshots: &[ToolSnapshot], before: usize) -> Option<&ToolSnapshot> {
    snapshots
        .iter()
        .rev()
        .find(|snapshot| snapshot.node < before)
        .or_else(|| snapshots.first())
}
