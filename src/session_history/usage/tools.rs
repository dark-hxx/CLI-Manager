//! 工具调用按内置、MCP、Skill 分层计数。只保留名称与次数，不保留参数和输出。
use super::super::context_composition::mcp_parts;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

const MAX_NAMES: usize = 128;

#[derive(Default, Clone)]
pub(crate) struct ToolCalls {
    pub builtin: BTreeMap<String, u64>,
    /// 服务器 → 工具 → 次数。
    pub mcp: BTreeMap<String, BTreeMap<String, u64>>,
    /// Skill 与用户输入的斜杠命令；后者和 Codex 读取技能的命令不另计调用次数。
    pub skills: BTreeMap<String, u64>,
}

fn valid(name: &str) -> bool {
    !name.is_empty() && name.len() <= 96 && !name.contains(char::is_control)
}

fn bump(counts: &mut BTreeMap<String, u64>, name: &str) {
    if valid(name) && (counts.len() < MAX_NAMES || counts.contains_key(name)) {
        *counts.entry(name.into()).or_default() += 1;
    }
}

impl ToolCalls {
    pub(crate) fn is_empty(&self) -> bool {
        self.builtin.is_empty() && self.mcp.is_empty() && self.skills.is_empty()
    }

    fn mcp(&mut self, server: &str, tool: &str) {
        if valid(server) && (self.mcp.len() < MAX_NAMES || self.mcp.contains_key(server)) {
            let tool = if valid(tool) { tool } else { server };
            bump(self.mcp.entry(server.into()).or_default(), tool);
        }
    }

    pub(super) fn record(&mut self, name: &str) {
        self.named(name);
    }

    fn named(&mut self, name: &str) {
        match mcp_parts(name) {
            Some((server, tool)) => self.mcp(server, tool),
            None => bump(&mut self.builtin, name),
        }
    }

    pub(super) fn claude(&mut self, block: &Value) {
        let name = block["name"].as_str().unwrap_or_default();
        if name == "Skill" {
            let skill = block["input"]["skill"].as_str().unwrap_or(name);
            bump(&mut self.skills, skill.trim());
        } else {
            self.named(name);
        }
    }

    /// 记录用户消息中的斜杠命令；标签顺序因 Claude 版本而异。
    pub(super) fn command(&mut self, message: &str) {
        if let Some(name) = message
            .trim_start()
            .starts_with("<command-")
            .then(|| message.split_once("<command-name>"))
            .flatten()
            .and_then(|(_, rest)| rest.split_once("</command-name>"))
        {
            bump(&mut self.skills, name.0.trim().trim_start_matches('/'));
        }
    }

    /// 返回是否为首次出现的工具调用。
    pub(super) fn codex(&mut self, payload: &Value, seen: &mut HashSet<String>) -> bool {
        let Some(call) = codex_call(payload) else {
            return false;
        };
        if call.id.is_some_and(|id| !seen.insert(format!("call:{id}"))) {
            return false;
        }
        match call.server {
            Some(server) => self.mcp(server, call.name),
            None => self.named(call.name),
        }
        for skill in codex_skills(payload) {
            bump(&mut self.skills, &skill);
        }
        true
    }
}

struct Call<'a> {
    name: &'a str,
    server: Option<&'a str>,
    id: Option<&'a str>,
}

// 直接调用写成 function_call，随后可能再以同一编号写完成事件。`exec` 编排内的命令和
// MCP 调用只有 item_completed，漏读就只剩 exec 本身。
fn codex_call(payload: &Value) -> Option<Call<'_>> {
    let (name, server, id) = match payload["type"].as_str()? {
        "function_call" | "custom_tool_call" => {
            let name = payload["name"].as_str().unwrap_or_default();
            (
                name.strip_prefix("functions.").unwrap_or(name),
                payload["namespace"]
                    .as_str()
                    .and_then(mcp_parts)
                    .map(|(server, _)| server),
                &payload["call_id"],
            )
        }
        "mcp_tool_call_begin" | "mcp_tool_call_end" => {
            let call = &payload["invocation"];
            let server = call["server"].as_str()?;
            (
                call["tool"].as_str().unwrap_or(server),
                Some(server),
                &payload["call_id"],
            )
        }
        "web_search_call" => ("web_search", None, &payload["id"]),
        "item_completed" => {
            let item = &payload["item"];
            // 与直接调用的名称一致，两种写法归入同一项。
            let (name, server) = match item["type"].as_str()? {
                "CommandExecution" => ("exec_command", None),
                "FileChange" => ("apply_patch", None),
                "WebSearch" => ("web_search", None),
                "ImageView" => ("view_image", None),
                "Extension" => (item["kind"].as_str()?, None),
                kind if kind.ends_with("ToolCall") => {
                    let server = item["server"].as_str();
                    (item["tool"].as_str().or(server)?, server)
                }
                _ => return None,
            };
            (name, server, &item["id"])
        }
        _ => return None,
    };
    Some(Call {
        name,
        server,
        id: id.as_str().filter(|id| !id.is_empty()),
    })
}

fn codex_command(payload: &Value) -> Option<String> {
    let parsed;
    let command = match payload["type"].as_str()? {
        "item_completed" => &payload["item"]["command"],
        "function_call"
            if matches!(
                payload["name"].as_str(),
                Some("exec_command" | "shell" | "shell_command")
            ) =>
        {
            parsed = serde_json::from_str::<Value>(payload["arguments"].as_str()?).ok()?;
            parsed.get("cmd").or_else(|| parsed.get("command"))?
        }
        _ => return None,
    };
    match command {
        Value::String(text) => Some(text.clone()),
        Value::Array(parts) => Some(
            parts
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        _ => None,
    }
}

// Codex 没有 Skill 工具，模型用命令读取 `skills/<名称>/SKILL.md` 加载技能。
// 只认具体路径，通配和列目录不算；同一命令重复读取只计一次。
fn codex_skills(payload: &Value) -> Vec<String> {
    let mut skills = Vec::new();
    let Some(command) = codex_command(payload).filter(|text| text.contains("SKILL.md")) else {
        return skills;
    };
    let command = command.replace('\\', "/");
    for (end, marker) in command.match_indices("/SKILL.md") {
        if command[end + marker.len()..]
            .starts_with(|c: char| c.is_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            continue;
        }
        let mut segments = command[..end].rsplit('/').filter(|part| !part.is_empty());
        let name = segments.next().unwrap_or_default();
        let root = segments
            .find(|part| *part != ".system")
            // 根目录前可能连着命令文本，例如 `Get-Content 'skills`。
            .and_then(|part| {
                part.rsplit(|c: char| c.is_whitespace() || "'\"`=(".contains(c))
                    .next()
            });
        if root == Some("skills")
            && !matches!(name, "." | "..")
            && !name.contains(|c: char| c.is_whitespace() || "*?[]{}$<>|'\"`".contains(c))
            && !skills.iter().any(|skill| skill == name)
        {
            skills.push(name.to_owned());
        }
    }
    skills
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn counts(map: &BTreeMap<String, u64>) -> Vec<(&str, u64)> {
        map.iter().map(|(name, n)| (name.as_str(), *n)).collect()
    }

    #[test]
    fn claude_calls_split_into_builtin_mcp_and_skill_layers() {
        let mut tools = ToolCalls::default();
        for block in [
            json!({"name":"Read"}),
            json!({"name":"Read"}),
            json!({"name":"mcp__gitnexus__impact"}),
            json!({"name":"mcp__gitnexus__impact"}),
            json!({"name":"mcp__gitnexus__query"}),
            json!({"name":"mcp__ssh-mcp-server__execute-command"}),
            json!({"name":"Skill","input":{"skill":"ac-commit"}}),
            json!({"name":"Skill","input":{"skill":"mini-trellis:remember"}}),
            json!({"name":"bad\nname"}),
        ] {
            tools.claude(&block);
        }
        tools.command("<command-name>/clear</command-name>\n<command-args></command-args>");
        tools
            .command("<command-message>x</command-message><command-name>/ac-commit</command-name>");
        tools.command("正文提到 <command-name>/fake</command-name> 不算命令");
        assert_eq!(counts(&tools.builtin), [("Read", 2)]);
        assert_eq!(
            counts(&tools.mcp["gitnexus"]),
            [("impact", 2), ("query", 1)]
        );
        assert_eq!(
            counts(&tools.mcp["ssh-mcp-server"]),
            [("execute-command", 1)]
        );
        assert_eq!(
            counts(&tools.skills),
            [("ac-commit", 2), ("clear", 1), ("mini-trellis:remember", 1)]
        );
    }

    #[test]
    fn codex_nested_items_count_once_and_keep_their_server() {
        let mut tools = ToolCalls::default();
        let mut seen = HashSet::new();
        let item = |item: Value| json!({"type":"item_completed","item":item});
        let mut fresh = 0;
        for payload in [
            json!({"type":"custom_tool_call","call_id":"c1","name":"exec"}),
            item(
                json!({"type":"CommandExecution","id":"exec-1","command":["pwsh","-Command",
                r"Get-Content 'C:\Users\me\.codex\skills\ac-plan\SKILL.md'"]}),
            ),
            item(json!({"type":"McpToolCall","id":"exec-2","server":"dbx","tool":"dbx_query"})),
            item(json!({"type":"CollabAgentToolCall","id":"exec-3","tool":"spawn_agent"})),
            // 思考和回复同样写成 item_completed，不是工具。
            item(json!({"type":"Reasoning","id":"rs_1"})),
            // 直接调用与它的完成事件编号相同。
            json!({"type":"function_call","call_id":"c2","name":"impact","namespace":"mcp__gitnexus"}),
            json!({"type":"mcp_tool_call_end","call_id":"c2",
                "invocation":{"server":"gitnexus","tool":"impact"}}),
            json!({"type":"function_call","call_id":"c3","name":"exec_command",
                "arguments":r#"{"cmd":"cat skills/.system/imagegen/SKILL.md skills/*/SKILL.md"}"#}),
            item(json!({"type":"CommandExecution","id":"c3","command":["cat"]})),
        ] {
            fresh += u64::from(tools.codex(&payload, &mut seen));
        }
        assert_eq!(fresh, 6);
        assert_eq!(
            counts(&tools.builtin),
            [("exec", 1), ("exec_command", 2), ("spawn_agent", 1)]
        );
        assert_eq!(counts(&tools.mcp["dbx"]), [("dbx_query", 1)]);
        assert_eq!(counts(&tools.mcp["gitnexus"]), [("impact", 1)]);
        assert_eq!(counts(&tools.skills), [("ac-plan", 1), ("imagegen", 1)]);
    }
}
