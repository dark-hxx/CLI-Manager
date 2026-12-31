//! 给主控端选目录用：只列目录，不读文件内容。
use super::rules;
use crate::agent::{projects::strip_win_verbatim, rpc::Caller};
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use serde_json::{Value, json};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const MAX_ENTRIES: usize = 1000;

fn io_error(err: std::io::Error) -> RpcError {
    match err.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => {
            RpcError::new(ErrorCode::NotFound, "folder not found")
        }
        ErrorKind::AlreadyExists => RpcError::new(
            ErrorCode::AlreadyExists,
            "an item with this name already exists",
        ),
        _ => RpcError::new(ErrorCode::PathForbidden, "folder is not accessible"),
    }
}

fn folder(raw: &str) -> Result<PathBuf, RpcError> {
    let path = PathBuf::from(raw.trim());
    if raw.chars().any(char::is_control) || !path.is_absolute() {
        return Err(rules::refused(
            "请填写对方电脑上的绝对路径",
            "Enter an absolute path on the remote computer",
        ));
    }
    let path = fs::canonicalize(path).map_err(io_error)?;
    if !path.is_dir() {
        return Err(io_error(ErrorKind::NotADirectory.into()));
    }
    Ok(path)
}

pub(super) fn list(caller: &Caller, params: &Value) -> Result<Value, RpcError> {
    let path = match params["path"].as_str().filter(|p| !p.trim().is_empty()) {
        Some(raw) => folder(raw)?,
        None => crate::user_env::home()
            .and_then(|home| fs::canonicalize(home).ok())
            .ok_or_else(|| io_error(ErrorKind::NotFound.into()))?,
    };
    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in fs::read_dir(&path).map_err(io_error)? {
        if caller.cancelled() {
            return Err(RpcError::new(ErrorCode::Cancelled, "cancelled"));
        }
        let Ok(entry) = entry else { continue };
        // 跟随链接：指向目录的链接也能进入。
        if !entry
            .file_type()
            .is_ok_and(|t| t.is_dir() || (t.is_symlink() && entry.path().is_dir()))
        {
            continue;
        }
        if entries.len() == MAX_ENTRIES {
            truncated = true;
            break;
        }
        // 名称无法用文本表示的目录传过去也打不开。
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let hidden = is_hidden(&entry, &name);
        entries.push((name, strip_win_verbatim(&entry.path()), hidden));
    }
    entries.sort_by_cached_key(|(name, ..)| name.to_lowercase());
    let entries: Vec<_> = entries
        .into_iter()
        .map(|(name, path, hidden)| json!({ "name": name, "path": path, "hidden": hidden }))
        .collect();
    Ok(json!({
        "path": strip_win_verbatim(&path),
        "parent": path.parent().map(strip_win_verbatim),
        "entries": entries,
        "roots": roots(),
        "truncated": truncated,
    }))
}

pub(super) fn create(params: &Value) -> Result<Value, RpcError> {
    let parent = folder(super::str_param(params, "path")?)?;
    let name = super::str_param(params, "name")?.trim();
    if !valid_name(name) {
        return Err(rules::refused(
            "请输入有效的文件夹名称",
            "Enter a valid folder name",
        ));
    }
    let path = parent.join(name);
    fs::create_dir(&path).map_err(io_error)?;
    Ok(json!({ "path": strip_win_verbatim(&path) }))
}

/// 只能是一级名称，按 Windows 与 Unix 中更严的一方判断。
fn valid_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let device = ["CON", "PRN", "AUX", "NUL"]
        .iter()
        .any(|d| stem.eq_ignore_ascii_case(d))
        || stem.len() == 4
            && stem.is_ascii()
            && ["COM", "LPT"]
                .iter()
                .any(|d| stem[..3].eq_ignore_ascii_case(d))
            && stem.as_bytes()[3].is_ascii_digit();
    rules::label(name, 255)
        && !name.contains(['/', '\\', '<', '>', ':', '"', '|', '?', '*'])
        && !name.ends_with('.')
        && !device
}

#[cfg(windows)]
fn is_hidden(entry: &fs::DirEntry, name: &str) -> bool {
    use std::os::windows::fs::MetadataExt;
    const HIDDEN: u32 = 0x2;
    name.starts_with('.')
        || entry
            .metadata()
            .is_ok_and(|m| m.file_attributes() & HIDDEN != 0)
}

#[cfg(not(windows))]
fn is_hidden(_: &fs::DirEntry, name: &str) -> bool {
    name.starts_with('.')
}

fn roots() -> Vec<Value> {
    let mut roots = Vec::new();
    if let Some(home) = crate::user_env::home() {
        roots.push(json!({ "name": "~", "path": strip_win_verbatim(&home) }));
    }
    for drive in drives() {
        let path = strip_win_verbatim(Path::new(&drive));
        roots.push(json!({ "name": path, "path": path }));
    }
    roots
}

#[cfg(windows)]
fn drives() -> Vec<String> {
    // 只看有哪些盘符，不逐个访问：断开的网络盘会卡很久。
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .collect()
}

#[cfg(not(windows))]
fn drives() -> Vec<String> {
    vec!["/".into()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_are_one_plain_level() {
        for bad in [
            "", "..", ".", "a/b", r"a\b", "nul", "COM1.txt", "a:b", "x.", "a\0",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        for good in ["src", ".config", "项目 1", "common", "v1.2"] {
            assert!(valid_name(good), "{good:?}");
        }
    }
}
