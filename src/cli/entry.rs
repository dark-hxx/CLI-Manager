//! 会话记录的公共读法：这一行是谁说的，其中每一段是文字、工具调用还是结果。
//! 只借用原文，不清洗、不截断、不筛选；显示多少、藏起哪些由使用者决定。
use super::text::string;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    User,
    Assistant,
    System,
}

/// 记录里的一行。
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry<'a> {
    /// 单独写成一行的工具调用、结果或思考没有角色。
    pub(crate) role: Option<Role>,
    pub(crate) parts: &'a [Value],
    /// 消息所在的对象，供使用者核对归属。
    pub(crate) source: &'a Value,
    /// 同一条消息的另一份写法，缺少正式消息时才用。
    pub(crate) echo: bool,
    /// CLI 给模型看的说明，不是对话。
    pub(crate) meta: bool,
    /// 是否属于子代理；没有写明时为空。
    pub(crate) side: Option<bool>,
    /// 从这一行起使用的模型。
    pub(crate) model: Option<&'a str>,
}

impl<'a> Entry<'a> {
    pub(super) fn new(role: Option<Role>, parts: &'a [Value], source: &'a Value) -> Self {
        Self {
            role,
            parts,
            source,
            echo: false,
            meta: false,
            side: None,
            model: None,
        }
    }

    pub(crate) fn blocks(&self) -> impl Iterator<Item = Block<'a>> + use<'a> {
        self.parts.iter().filter_map(block)
    }

    pub(crate) fn text(&self) -> String {
        joined(self.parts)
    }
}

/// 消息里的一段。
#[derive(Clone, Copy, Debug)]
pub(crate) enum Block<'a> {
    Text(&'a str),
    Thought(&'a Value),
    Call {
        id: &'a str,
        name: &'a str,
        input: &'a Value,
    },
    Result {
        id: &'a str,
        content: &'a Value,
        failed: bool,
    },
    /// 以文件路径为键的改动。
    Changes {
        files: &'a Value,
        failed: bool,
    },
    Fault {
        kind: &'a str,
        message: &'a Value,
    },
    Image(&'a Value),
    File,
    Encrypted,
    /// 不认识的类型，只知道里面的文字。
    Unknown(&'a str),
}

/// 内容可以是一段文字、一组分段，或只有一段时的那一段。
pub(crate) fn parts(content: &Value) -> &[Value] {
    match content {
        Value::Null => &[],
        Value::Array(parts) => parts,
        _ => std::slice::from_ref(content),
    }
}

pub(crate) fn block(value: &Value) -> Option<Block<'_>> {
    if let Some(text) = value.as_str() {
        return Some(Block::Text(text));
    }
    let kind = string(&value["type"]);
    if !value["encrypted_content"].is_null() && kind != "reasoning" {
        return Some(Block::Encrypted);
    }
    let id = |keys: [&str; 2]| {
        let id = keys.iter().find_map(|key| value[*key].as_str());
        id.unwrap_or_default()
    };
    Some(match kind {
        "text" | "Text" | "input_text" | "output_text" | "summary_text" => {
            Block::Text(value["text"].as_str()?)
        }
        "thinking" => Block::Thought(&value["thinking"]),
        "reasoning" => Block::Thought(&value["summary"]),
        "tool_use" | "function_call" | "custom_tool_call" => Block::Call {
            id: id(["call_id", "id"]),
            name: string(&value["name"]),
            input: value.get("arguments").unwrap_or(&value["input"]),
        },
        "tool_result" | "function_call_output" | "custom_tool_call_output" => Block::Result {
            id: id(["call_id", "tool_use_id"]),
            content: value.get("output").unwrap_or(&value["content"]),
            failed: value["is_error"] == true,
        },
        "patch_apply_end" => Block::Changes {
            files: &value["changes"],
            failed: value["success"] == false,
        },
        "error" | "turn_aborted" => Block::Fault {
            kind,
            message: &value["message"],
        },
        "encrypted_content" | "redacted_thinking" => Block::Encrypted,
        "image" | "image_url" | "input_image" | "output_image" => Block::Image(value),
        "document" | "file" | "input_file" => Block::File,
        _ => Block::Unknown(value["text"].as_str()?),
    })
}

fn joined(parts: &[Value]) -> String {
    let texts = parts.iter().filter_map(|part| match block(part)? {
        Block::Text(text) => Some(text),
        _ => None,
    });
    texts.collect::<Vec<_>>().join("\n")
}

/// 内容里的文字，每段一行，不含工具、图片与不认识的类型。
pub(crate) fn text(content: &Value) -> String {
    joined(parts(content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cli::adapter, model::Tool};
    use serde_json::json;

    fn read(tool: Tool, row: &Value) -> Option<(Option<Role>, Vec<String>)> {
        let entry = adapter(tool)?.entry(row)?;
        let blocks = entry.blocks().map(|block| match block {
            Block::Text(text) => text.to_owned(),
            Block::Call { id, name, .. } => format!("{name}#{id}"),
            Block::Result { id, failed, .. } => format!("result#{id}:{failed}"),
            other => format!("{other:?}")
                .split([' ', '('])
                .next()
                .unwrap()
                .into(),
        });
        Some((entry.role, blocks.collect()))
    }

    #[test]
    fn both_clis_are_read_into_the_same_shape() {
        let claude = json!({"type":"assistant","message":{"role":"assistant","content":[
            {"type":"thinking","thinking":"想"},{"type":"text","text":"我来看看"},
            {"type":"tool_use","id":"t1","name":"Bash","input":{"command":"ls"}}]}});
        assert_eq!(
            read(Tool::Claude, &claude).unwrap(),
            (
                Some(Role::Assistant),
                vec!["Thought".into(), "我来看看".into(), "Bash#t1".into()]
            )
        );
        let done = json!({"type":"user","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"t1","content":"ok","is_error":true}]}});
        assert_eq!(
            read(Tool::Claude, &done).unwrap(),
            (Some(Role::User), vec!["result#t1:true".into()])
        );
        let item = |payload: Value| json!({"type":"response_item","payload":payload});
        let said = item(json!({"type":"message","role":"assistant",
            "content":[{"type":"output_text","text":"我来看看"}]}));
        assert_eq!(
            read(Tool::Codex, &said).unwrap(),
            (Some(Role::Assistant), vec!["我来看看".into()])
        );
        let call = item(
            json!({"type":"function_call","id":"fc","call_id":"c1","name":"shell","arguments":"{}"}),
        );
        assert_eq!(
            read(Tool::Codex, &call).unwrap(),
            (None, vec!["shell#c1".into()])
        );
        let output = item(json!({"type":"function_call_output","call_id":"c1","output":"ok"}));
        assert_eq!(read(Tool::Codex, &output).unwrap().1, ["result#c1:false"]);
    }

    #[test]
    fn copies_hidden_rows_and_contradictions_are_marked() {
        let codex = adapter(Tool::Codex).unwrap();
        let copy = json!({"type":"event_msg","payload":{"type":"agent_message","message":"答"}});
        let copy = codex.entry(&copy).unwrap();
        assert!(copy.echo && copy.role == Some(Role::Assistant) && copy.text() == "答");
        let claude = adapter(Tool::Claude).unwrap();
        let row = |fields: Value| {
            let mut row = json!({"type":"user","message":{"role":"user","content":"问"}});
            for (key, value) in fields.as_object().unwrap() {
                row[key] = value.clone();
            }
            row
        };
        let hidden = row(json!({"isMeta":true,"isSidechain":false}));
        let hidden = claude.entry(&hidden).unwrap();
        assert!(hidden.meta && hidden.side == Some(false));
        // 角色前后矛盾的不采用。
        let odd = row(json!({"type":"assistant"}));
        assert!(claude.entry(&odd).is_none());
        assert!(claude.entry(&json!({"type":"system"})).is_none());
        // 压缩记录只有加密内容，不是对话。
        let packed =
            json!({"type":"response_item","payload":{"type":"compaction","encrypted_content":"x"}});
        assert!(codex.entry(&packed).is_none());
    }

    #[test]
    fn secrets_and_attachments_never_come_out_as_text() {
        let content = json!([
            {"type":"text","text":"看图"},
            {"type":"image","source":{"data":"AAAA"}},
            {"type":"text","text":"密","encrypted_content":"x"},
            {"type":"redacted_thinking","data":"y"},
            {"type":"novel","text":"新类型"},
        ]);
        assert_eq!(text(&content), "看图");
        let kinds: Vec<_> = parts(&content).iter().filter_map(block).collect();
        assert!(matches!(
            kinds[1..],
            [
                Block::Image(_),
                Block::Encrypted,
                Block::Encrypted,
                Block::Unknown("新类型")
            ]
        ));
    }
}
