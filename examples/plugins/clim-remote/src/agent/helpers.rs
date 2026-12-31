//! Read-only and session-scoped auxiliary RPCs for remote conversation mode
//! and live stats (`git_branch`, `mention_paths`, `upload_attachment`,
//! `read_cli_history`, `read_model_catalog`, `fetch_transcript_image`).
#![allow(dead_code)]

use crate::agent::projects::resolve_inside_project;
use clim_plugin_sdk::bridge::{ErrorCode, RpcError};
use ignore::WalkBuilder;
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::Command,
};

pub const MAX_MENTION_PATHS: usize = 100_000;
pub const MAX_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
pub const MAX_HISTORY_BYTES: u64 = 1024 * 1024;
pub const MAX_HISTORY_ENTRIES: usize = 200;
pub const MAX_MODEL_CATALOG_BYTES: usize = 512 * 1024;
pub const MAX_TRANSCRIPT_IMAGE_BYTES: usize = 20 * 1024 * 1024;

pub fn git_branch(project_root: &Path) -> Option<String> {
    let output = Command::new("git")
        .current_dir(project_root)
        .args([
            "-c",
            "core.fsmonitor=false",
            "-c",
            "diff.external=",
            "rev-parse",
            "--abbrev-ref",
            "HEAD",
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let name = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return None;
    }
    if name == "HEAD" {
        let short = Command::new("git")
            .current_dir(project_root)
            .args(["rev-parse", "--short", "HEAD"])
            .output()
            .ok()?;
        if short.status.success() {
            let hash = String::from_utf8_lossy(&short.stdout).trim().to_owned();
            if !hash.is_empty() && hash.len() <= 32 {
                return Some(format!("HEAD@{hash}"));
            }
        }
    }
    Some(name)
}

/// Collect relative paths respecting `.gitignore`, skipping `.git` and never reading contents.
pub fn mention_paths(
    project_root: &Path,
    prefix: &str,
    limit: usize,
) -> Result<(Vec<String>, bool), RpcError> {
    let base = if prefix.trim().is_empty() {
        project_root.to_path_buf()
    } else {
        resolve_inside_project(project_root, prefix.trim_end_matches('/'))?
    };
    let cap = limit.clamp(1, MAX_MENTION_PATHS);
    let canon_root = fs::canonicalize(project_root)
        .map_err(|_| RpcError::new(ErrorCode::PathForbidden, "project root unavailable"))?;

    let mut paths = Vec::new();
    let mut truncated = false;
    let walker = WalkBuilder::new(&base)
        .hidden(false)
        .follow_links(false)
        .git_ignore(true)
        .filter_entry(|e| e.file_name() != ".git")
        .build();

    for entry in walker.flatten() {
        let path = entry.path();
        if path == base {
            continue;
        }
        let Ok(canon) = fs::canonicalize(path) else {
            continue;
        };
        let Ok(rel) = canon.strip_prefix(&canon_root) else {
            continue;
        };
        let mut s = rel.to_string_lossy().replace('\\', "/");
        if entry.file_type().is_some_and(|ft| ft.is_dir()) {
            s.push('/');
        }
        if paths.len() >= cap {
            truncated = true;
            break;
        }
        paths.push(s);
    }
    Ok((paths, truncated))
}

/// Per-session temporary directory store for uploaded conversation attachments.
/// Every file created here is deleted when the session exits or is killed.
pub struct AttachmentStore {
    root: PathBuf,
}

impl AttachmentStore {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            root: data_dir.join("tmp"),
        }
    }

    pub fn session_dir(&self, session_id: &str) -> PathBuf {
        self.root.join(session_id)
    }

    pub fn save(&self, session_id: &str, raw_name: &str, bytes: &[u8]) -> Result<String, RpcError> {
        if bytes.len() > MAX_ATTACHMENT_BYTES {
            return Err(RpcError::new(
                ErrorCode::LimitExceeded,
                "attachment exceeds 20 MiB limit",
            ));
        }
        if !valid_token(session_id) {
            return Err(RpcError::new(
                ErrorCode::PathForbidden,
                "invalid session id",
            ));
        }
        let safe_name = sanitize_filename(raw_name);
        let dir = self.root.join(session_id);
        fs::create_dir_all(&dir)
            .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to create temp dir"))?;
        let unique = format!(
            "{}-{safe_name}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        );
        let target = dir.join(unique);
        fs::write(&target, bytes)
            .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to write attachment"))?;
        Ok(crate::agent::projects::strip_win_verbatim(&target))
    }

    pub fn cleanup_session(&self, session_id: &str) {
        if !valid_token(session_id) {
            return;
        }
        let dir = self.root.join(session_id);
        let _ = fs::remove_dir_all(dir);
    }
}

fn valid_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn sanitize_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "attachment.bin".into());
    let clean: String = base
        .chars()
        .filter(|c| {
            !c.is_control() && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .collect();
    if clean.is_empty() || clean == "." || clean == ".." {
        "attachment.bin".into()
    } else {
        clean.chars().take(96).collect()
    }
}

pub fn read_cli_history(tool: &str, limit: usize) -> Result<Vec<String>, RpcError> {
    let Some(home) = crate::user_env::home() else {
        return Ok(Vec::new());
    };
    let path = match tool {
        "claude" => home.join(".claude").join("history.jsonl"),
        "codex" => home.join(".codex").join("history.jsonl"),
        "agy" => home.join(".antigravity").join("history.jsonl"),
        _ => return Ok(Vec::new()),
    };
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let mut f = File::open(&path)
        .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to read history.jsonl"))?;
    let len = f
        .metadata()
        .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to stat history.jsonl"))?
        .len();
    let start = len.saturating_sub(MAX_HISTORY_BYTES);
    f.seek(SeekFrom::Start(start))
        .map_err(|_| RpcError::new(ErrorCode::Internal, "history seek failed"))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)
        .map_err(|_| RpcError::new(ErrorCode::Internal, "history read failed"))?;
    let slice = if start > 0 {
        memchr::memchr(b'\n', &buf)
            .map(|i| &buf[i + 1..])
            .unwrap_or(&[])
    } else {
        &buf
    };
    let cap = limit.clamp(1, MAX_HISTORY_ENTRIES);
    let mut out = Vec::new();
    for line in String::from_utf8_lossy(slice).lines().rev() {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(line)
            && let Some(text) = v
                .get("display")
                .or_else(|| v.get("text"))
                .and_then(|s| s.as_str())
            && !text.is_empty()
        {
            out.push(text.to_owned());
            if out.len() >= cap {
                break;
            }
        }
    }
    Ok(out)
}

pub fn read_model_catalog(tool: &str) -> Result<String, RpcError> {
    if tool != "codex" {
        return Ok("{}".into());
    }
    let Some(home) = crate::user_env::home() else {
        return Ok("{}".into());
    };
    let path = home.join(".codex").join("models_cache.json");
    if !path.is_file() {
        return Ok("{}".into());
    }
    let meta = fs::metadata(&path)
        .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to stat models cache"))?;
    if meta.len() as usize > MAX_MODEL_CATALOG_BYTES {
        return Err(RpcError::new(
            ErrorCode::LimitExceeded,
            "model catalog exceeds 512 KiB limit",
        ));
    }
    let raw = fs::read_to_string(&path)
        .map_err(|_| RpcError::new(ErrorCode::Internal, "failed to read models cache"))?;
    let mut v: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|_| RpcError::new(ErrorCode::Internal, "invalid models cache JSON"))?;
    strip_secret_fields(&mut v);
    serde_json::to_string(&v)
        .map_err(|_| RpcError::new(ErrorCode::Internal, "serialize models cache failed"))
}

fn strip_secret_fields(v: &mut serde_json::Value) {
    match v {
        serde_json::Value::Object(map) => {
            map.retain(|k, _| {
                let low = k.to_ascii_lowercase();
                !(low.contains("key")
                    || low.contains("token")
                    || low.contains("secret")
                    || low.contains("password")
                    || low.contains("auth"))
            });
            for val in map.values_mut() {
                strip_secret_fields(val);
            }
        }
        serde_json::Value::Array(arr) => {
            for val in arr {
                strip_secret_fields(val);
            }
        }
        _ => {}
    }
}

pub fn fetch_transcript_image(
    project_root: &Path,
    session_tmp_dir: &Path,
    ref_key: &str,
) -> Result<Vec<u8>, RpcError> {
    let path = resolve_inside_project(project_root, ref_key)
        .or_else(|_| resolve_inside_project(session_tmp_dir, ref_key))?;
    let meta = fs::metadata(&path)
        .map_err(|_| RpcError::new(ErrorCode::PathForbidden, "image not found"))?;
    if !meta.is_file() {
        return Err(RpcError::new(
            ErrorCode::PathForbidden,
            "not a regular file",
        ));
    }
    if meta.len() as usize > MAX_TRANSCRIPT_IMAGE_BYTES {
        return Err(RpcError::new(
            ErrorCode::LimitExceeded,
            "image exceeds 20 MiB limit",
        ));
    }
    fs::read(&path).map_err(|_| RpcError::new(ErrorCode::Internal, "failed to read image"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_store_enforces_limit_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let store = AttachmentStore::new(dir.path());
        let saved = store.save("s-1", "../evil:pic.png", b"pngdata").unwrap();
        assert!(Path::new(&saved).is_file());
        assert!(!saved.contains("evil:pic"));

        let big = vec![0u8; MAX_ATTACHMENT_BYTES + 1];
        assert_eq!(
            store.save("s-1", "huge.bin", &big).unwrap_err().code,
            ErrorCode::LimitExceeded as i32
        );

        store.cleanup_session("s-1");
        assert!(!Path::new(&saved).exists());
    }

    #[test]
    fn mention_paths_skips_git_and_blocks_escape() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join(".git")).unwrap();
        fs::write(root.path().join(".git/config"), "ignored").unwrap();
        fs::create_dir_all(root.path().join("src")).unwrap();
        fs::write(root.path().join("src/lib.rs"), "pub fn a(){}").unwrap();

        let (paths, truncated) = mention_paths(root.path(), "", 100).unwrap();
        assert!(!truncated);
        assert!(paths.iter().any(|p| p == "src/lib.rs"));
        assert!(!paths.iter().any(|p| p.contains(".git")));

        assert_eq!(
            mention_paths(root.path(), "../outside", 10)
                .unwrap_err()
                .code,
            ErrorCode::PathForbidden as i32
        );
    }
}
