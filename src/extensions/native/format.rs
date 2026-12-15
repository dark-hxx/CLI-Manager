use super::{Issue, Servers, Tool};
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, SeqAccess, Visitor},
};
use serde_json::value::{RawValue, to_raw_value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};
use toml_edit::{Array, DocumentMut, Item, Table, value};
use zeroize::Zeroizing;

const DISABLED: [&str; 2] = ["disabledMcpServers", "disabled_mcp_servers"];

/// None 表示与保存结果完全相同；检查和无改动的预览都不得触发重新格式化或生成备份。
pub(super) fn project(
    tool: Tool,
    original: Option<&[u8]>,
    saved: &Servers,
    desired: &Servers,
) -> Result<Option<Zeroizing<Vec<u8>>>, Issue> {
    let bytes = original.unwrap_or(if tool == Tool::Claude { b"{}" } else { b"" });
    let plain = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut out = Zeroizing::new(bytes[..bytes.len() - plain.len()].to_vec());
    match tool {
        Tool::Claude => claude(plain, saved, desired, &mut out)?,
        Tool::Codex => codex(plain, saved, desired, &mut out)?,
        _ => return Err(Issue::Unsafe),
    }
    Ok((saved != desired).then_some(out))
}

// 只读解析阶段拒绝任何层级重复键（含等价转义），不能让后一个同名值覆盖前一个。
struct Unique;
impl<'de> Deserialize<'de> for Unique {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(Unique)
    }
}

impl<'de> Visitor<'de> for Unique {
    type Value = Unique;
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("JSON with unique object keys")
    }
    fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Unique, M::Error> {
        let mut keys = BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            if !keys.insert(key) {
                return Err(serde::de::Error::custom("duplicate key"));
            }
            map.next_value::<Unique>()?;
        }
        Ok(self)
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Unique, A::Error> {
        while seq.next_element::<Unique>()?.is_some() {}
        Ok(self)
    }
    fn visit_str<E>(self, _: &str) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_u64<E>(self, _: u64) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_i64<E>(self, _: i64) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_f64<E>(self, _: f64) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_unit<E>(self) -> Result<Unique, E> {
        Ok(self)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Unique, E> {
        Ok(self)
    }
}

type Fields<'a> = BTreeMap<String, &'a RawValue>;

fn claude(
    bytes: &[u8],
    saved: &Servers,
    desired: &Servers,
    out: &mut Vec<u8>,
) -> Result<(), Issue> {
    serde_json::from_slice::<Unique>(bytes).map_err(|_| Issue::Format)?;
    // 原始值保留外部对象的键顺序和数值精度，不能经 f64 往返改写无关配置。
    let mut root: Fields = serde_json::from_slice(bytes).map_err(|_| Issue::Format)?;
    for key in DISABLED {
        if let Some(raw) = root.get(key) {
            let names: Vec<String> = serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?;
            if names.iter().any(|name| desired.contains_key(name)) {
                return Err(Issue::Changed);
            }
        }
    }
    let mut servers: Fields = match root.get("mcpServers") {
        Some(raw) => serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?,
        None => Fields::new(),
    };
    for (name, old) in saved {
        let raw = servers.get(name).ok_or(Issue::Changed)?;
        let current: serde_json::Value =
            serde_json::from_str(raw.get()).map_err(|_| Issue::Format)?;
        if current != serde_json::to_value(old).map_err(|_| Issue::Format)? {
            return Err(Issue::Changed);
        }
    }
    if saved == desired {
        return Ok(());
    }
    for key in saved.keys() {
        if !desired.contains_key(key) {
            servers.remove(key);
        }
    }
    let mut updated = Vec::new();
    for (key, next) in desired {
        if !saved.contains_key(key) && servers.contains_key(key) {
            return Err(Issue::Changed);
        }
        if saved.get(key) != Some(next) {
            updated.push((key.clone(), to_raw_value(next).map_err(|_| Issue::Format)?));
        }
    }
    for (key, raw) in &updated {
        servers.insert(key.clone(), raw);
    }
    let raw = to_raw_value(&servers).map_err(|_| Issue::Format)?;
    root.insert("mcpServers".into(), &raw);
    serde_json::to_writer_pretty(&mut *out, &root).map_err(|_| Issue::Format)?;
    out.push(b'\n');
    Ok(())
}

fn codex(bytes: &[u8], saved: &Servers, desired: &Servers, out: &mut Vec<u8>) -> Result<(), Issue> {
    let source = std::str::from_utf8(bytes).map_err(|_| Issue::Format)?;
    let mut root: DocumentMut = source.parse().map_err(|_| Issue::Format)?;
    for key in DISABLED {
        if let Some(item) = root.get(key) {
            for entry in item.as_array().ok_or(Issue::Format)? {
                if desired.contains_key(entry.as_str().ok_or(Issue::Format)?) {
                    return Err(Issue::Changed);
                }
            }
        }
    }
    if root.get("mcp_servers").is_none() {
        root["mcp_servers"] = Item::Table(Table::new());
    }
    let servers = root["mcp_servers"]
        .as_table_like_mut()
        .ok_or(Issue::Format)?;
    for (name, old) in saved {
        let item = servers
            .get(name)
            .and_then(Item::as_table_like)
            .ok_or(Issue::Changed)?;
        let args = item
            .get("args")
            .and_then(Item::as_array)
            .ok_or(Issue::Changed)?;
        if item.len() != 2
            || item.get("command").and_then(Item::as_str) != Some(old.command.as_str())
            || !args
                .iter()
                .map(|arg| arg.as_str())
                .eq(old.args.iter().map(|arg| Some(arg.as_str())))
        {
            return Err(Issue::Changed);
        }
    }
    if saved == desired {
        return Ok(());
    }
    for key in saved.keys() {
        if !desired.contains_key(key) {
            servers.remove(key);
        }
    }
    for (key, next) in desired {
        if !saved.contains_key(key) && servers.contains_key(key) {
            return Err(Issue::Changed);
        }
        if saved.get(key) == Some(next) {
            continue;
        }
        let mut fields = Table::new();
        fields["command"] = value(next.command.as_str());
        fields["args"] = value(Array::from_iter(next.args.iter().map(String::as_str)));
        servers.insert(key, Item::Table(fields));
    }
    // 保留无关表、行内值、注释及排序。
    out.extend_from_slice(root.to_string().as_bytes());
    Ok(())
}
