//! 主机级 MCP 写回：只托管本程序确认写入的 command/args，绝不导入原生文件的其他内容。
use super::{
    ConfigIssue as Issue, apply_cli_config, deploy, inspect_cli_config,
    local::{MAX_BYTES, Manifest, Server, local_path, same_path},
};
use crate::model::Tool;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::File,
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::Zeroizing;

mod format;
#[cfg(test)]
mod tests;

type Servers = BTreeMap<String, Server>;

/// 工作区仅记录最后成功写回的本地定义。删除或编辑清单不能丢掉旧定义，否则无法检查外部修改。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct State(Vec<Binding>);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    tool: Tool,
    path: PathBuf,
    saved: Manifest,
}

impl Binding {
    fn matches(&self, tool: Tool, path: &Path) -> bool {
        self.tool == tool && same_path(&self.path, path)
    }
}

impl State {
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn valid(&self) -> bool {
        self.0.len() <= 32
            && self.0.iter().enumerate().all(|(i, item)| {
                valid_target(item.tool, &item.path)
                    && !item.saved.servers.is_empty()
                    && item.saved.preview().is_ok()
                    && !self.0[..i].iter().any(|b| b.matches(item.tool, &item.path))
            })
    }

    pub(super) fn enabled(&self, tool: Tool, path: &Path) -> &Servers {
        static EMPTY: Servers = Servers::new();
        self.0
            .iter()
            .find(|item| item.matches(tool, path))
            .map(|item| &item.saved.servers)
            .unwrap_or(&EMPTY)
    }
}

fn valid_target(tool: Tool, path: &Path) -> bool {
    let name = match tool {
        Tool::Claude => ".claude.json",
        Tool::Codex => "config.toml",
        _ => return false,
    };
    path.file_name().is_some_and(|part| part == name) && local_path(path)
}

// 传入 cli_home::config_dir 的结果。手选 Home 会为子进程显式设置 CLAUDE_CONFIG_DIR，
// 即便值与默认 ~/.claude 相同，也不能向默认的 ~/.claude.json 回退。
pub(super) fn config_path(tool: Tool, home: &Path, explicit: bool) -> PathBuf {
    match tool {
        Tool::Claude if !explicit && std::env::var_os("CLAUDE_CONFIG_DIR").is_none() => {
            home.with_file_name(".claude.json")
        }
        Tool::Claude => home.join(".claude.json"),
        Tool::Codex => home.join("config.toml"),
        _ => PathBuf::new(),
    }
}

// 默认 Claude 的配置文件与 .claude 同级。锁定已有 .claude 的完整祖先链，
// 而非放宽 deploy::lock_root 对用户主目录的限制。
pub(super) fn lock_anchor(path: &Path) -> Result<PathBuf, Issue> {
    let dir = path.parent().ok_or(Issue::Unsafe)?;
    if path.file_name().is_some_and(|part| part == ".claude.json")
        && dirs::home_dir().is_some_and(|home| same_path(&home, dir))
    {
        return Ok(dir.join(".claude"));
    }
    Ok(dir.to_path_buf())
}

/// 只在检查或预览时读取实际配置。任何同名外部项、被外部修改或被禁用的托管项均不能视为已同步。
pub(super) fn check(tool: Tool, path: &Path, state: &State) -> Result<(), Issue> {
    if !valid_target(tool, path) || !state.valid() {
        return Err(Issue::Unsafe);
    }
    let saved = state.enabled(tool, path);
    let bytes = inspect_cli_config(path)?.map(Zeroizing::new);
    format::project(tool, bytes.as_deref().map(Vec::as_slice), saved, saved)?;
    Ok(())
}

pub(super) struct Review {
    path: PathBuf,
    before: Option<Zeroizing<Vec<u8>>>,
    after: Option<Zeroizing<Vec<u8>>>,
    backup: PathBuf,
    next: State,
    // 预览与写回之间不允许替换目录链；文件本身由写回层独占比对。
    _parents: Vec<File>,
}

pub(super) struct Projection {
    pub(super) content: String,
    pub(super) selected: usize,
    pub(super) changed: bool,
    pub(super) fingerprint: Option<String>,
}

// 走与写回相同的解析、冲突和大小检查。只用清单内可信字段重新生成展示片段，
// 不向视图返回整份配置、备份内容或可提交的 Review。
pub(super) fn inspect(
    tool: Tool,
    path: PathBuf,
    state: State,
    desired: Servers,
) -> Result<Projection, Issue> {
    use sha1::{Digest, Sha1};
    let review = preview(tool, path, state, desired)?;
    let selected = review.next.enabled(tool, &review.path);
    let content = match format::project(tool, None, &Servers::new(), selected)? {
        Some(bytes) if tool == Tool::Claude => {
            let visible: Manifest = serde_json::from_slice(&bytes).map_err(|_| Issue::Format)?;
            serde_json::to_string_pretty(&visible).map_err(|_| Issue::Format)?
        }
        Some(bytes) => std::str::from_utf8(&bytes)
            .map_err(|_| Issue::Format)?
            .to_owned(),
        None => String::new(),
    };
    // 短指纹仅用于辨别文件版本；实际写回仍需逐字节比对。
    let fingerprint = review.before.as_ref().map(|bytes| {
        let digest = Sha1::digest(bytes.as_slice());
        format!(
            "{:016x}",
            u64::from_be_bytes(digest[..8].try_into().expect("SHA-1 prefix"))
        )
    });
    Ok(Projection {
        content,
        selected: selected.len(),
        changed: review.after.is_some(),
        fingerprint,
    })
}

pub(super) fn preview(
    tool: Tool,
    path: PathBuf,
    mut state: State,
    desired: Servers,
) -> Result<Review, Issue> {
    if !valid_target(tool, &path) || !state.valid() {
        return Err(Issue::Unsafe);
    }
    let saved = Manifest { servers: desired };
    saved.preview().map_err(|e| match e {
        super::local::Issue::Limit => Issue::Limit,
        _ => Issue::Format,
    })?;
    let parents = deploy::lock_root(&lock_anchor(&path)?, false)?;
    let before = inspect_cli_config(&path)?.map(Zeroizing::new);
    let after = format::project(
        tool,
        before.as_deref().map(Vec::as_slice),
        state.enabled(tool, &path),
        &saved.servers,
    )?;
    if let Some(bytes) = &after {
        if bytes.len() > MAX_BYTES {
            return Err(Issue::Limit);
        }
        // 写入前复核投影可被原生格式解析，且生成的每一项都与预览一致。
        format::project(tool, Some(bytes), &saved.servers, &saved.servers)?;
    }
    state.0.retain(|entry| !entry.matches(tool, &path));
    if !saved.servers.is_empty() {
        state.0.push(Binding {
            tool,
            path: path.clone(),
            saved,
        });
    }
    if !state.valid() {
        return Err(Issue::Limit);
    }
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| Issue::Io)?
        .as_nanos();
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or(Issue::Unsafe)?;
    let backup = path.with_file_name(format!("{name}.fardock-{stamp}.bak"));
    Ok(Review {
        path,
        before,
        after,
        backup,
        next: state,
        _parents: parents,
    })
}

impl Review {
    pub(super) fn backup(&self) -> Option<&Path> {
        (self.before.is_some() && self.after.is_some()).then_some(self.backup.as_path())
    }

    pub(super) fn apply(self) -> Result<State, Issue> {
        #[cfg(target_os = "macos")]
        deploy::verify_parents(
            &self._parents,
            &deploy::lock_root(&lock_anchor(&self.path)?, false)?,
        )?;
        if let Some(bytes) = self.after {
            apply_cli_config(
                &self.path,
                self.before.as_deref().map(Vec::as_slice),
                &bytes,
                &self.backup,
            )?;
        } else if inspect_cli_config(&self.path)?.map(Zeroizing::new) != self.before {
            return Err(Issue::Changed);
        }
        Ok(self.next)
    }
}
