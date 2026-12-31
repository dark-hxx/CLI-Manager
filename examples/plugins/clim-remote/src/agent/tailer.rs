//! Incremental JSONL tailer (`12 MiB` initial window, `512 KiB` batches,
//! `32 MiB` overlong-line skip) with atomic `native_parent` in `RESET` frames.
#![allow(dead_code)]

use anyhow::{Result, ensure};
use clim_plugin_sdk::bridge::telemetry::{LOG_FLAG_RESET, LOG_FLAG_TRUNCATED};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

pub const TAIL_INITIAL_WINDOW: u64 = 12 * 1024 * 1024;
pub const TAIL_BATCH_MAX: usize = 512 * 1024;
pub const TAIL_MAX_LINE: u64 = 32 * 1024 * 1024;

/// Encode a `remote.telemetry.v1` JSONL stream frame.
/// When `flags & LOG_FLAG_RESET != 0`, `native_parent` is atomically packed into the header.
pub fn encode_log_frame(
    flags: u8,
    file_id: u64,
    offset: u64,
    reset_parent: Option<&str>,
    lines: &[u8],
) -> Result<Vec<u8>> {
    let mut flags = flags;
    let is_reset = flags & LOG_FLAG_RESET != 0;
    let parent_bytes = if is_reset {
        let p = reset_parent.unwrap_or_default().as_bytes();
        ensure!(p.len() <= u16::MAX as usize, "native_parent too long");
        p
    } else {
        flags &= !LOG_FLAG_RESET;
        &[]
    };
    let header_len = 1 + 8 + 8 + if is_reset { 2 + parent_bytes.len() } else { 0 };
    let mut out = Vec::with_capacity(header_len + lines.len());
    out.push(flags);
    out.extend_from_slice(&file_id.to_be_bytes());
    out.extend_from_slice(&offset.to_be_bytes());
    if is_reset {
        out.extend_from_slice(&(parent_bytes.len() as u16).to_be_bytes());
        out.extend_from_slice(parent_bytes);
    }
    out.extend_from_slice(lines);
    Ok(out)
}

#[derive(Debug, PartialEq, Eq)]
pub struct DecodedLogFrame {
    pub flags: u8,
    pub file_id: u64,
    pub offset: u64,
    pub reset_parent: Option<String>,
    pub lines: Vec<u8>,
}

pub fn decode_log_frame(raw: &[u8]) -> io::Result<DecodedLogFrame> {
    if raw.len() < 17 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "truncated log frame header",
        ));
    }
    let flags = raw[0];
    let file_id = u64::from_be_bytes(raw[1..9].try_into().unwrap());
    let offset = u64::from_be_bytes(raw[9..17].try_into().unwrap());
    let mut rest = &raw[17..];
    let reset_parent = if flags & LOG_FLAG_RESET != 0 {
        if rest.len() < 2 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated RESET parent length",
            ));
        }
        let plen = u16::from_be_bytes(rest[..2].try_into().unwrap()) as usize;
        rest = &rest[2..];
        if rest.len() < plen {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "truncated RESET parent string",
            ));
        }
        let parent = std::str::from_utf8(&rest[..plen])
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "invalid UTF-8 parent"))?
            .to_owned();
        rest = &rest[plen..];
        Some(parent)
    } else {
        None
    };
    Ok(DecodedLogFrame {
        flags,
        file_id,
        offset,
        reset_parent,
        lines: rest.to_vec(),
    })
}

pub struct LogTailer {
    file: PathBuf,
    file_id: u64,
    native_parent: String,
    offset: u64,
    skipping: bool,
    need_reset: bool,
    initial_truncated: bool,
    window: u64,
    max_line: u64,
    batch_max: usize,
}

impl LogTailer {
    pub fn open(file: PathBuf, file_id: u64, native_parent: String) -> Self {
        Self {
            file,
            file_id,
            native_parent,
            offset: 0,
            skipping: false,
            need_reset: true,
            initial_truncated: false,
            window: TAIL_INITIAL_WINDOW,
            max_line: TAIL_MAX_LINE,
            batch_max: TAIL_BATCH_MAX,
        }
    }

    pub fn switch_source(&mut self, file: PathBuf, file_id: u64, native_parent: String) {
        self.file = file;
        self.file_id = file_id;
        self.native_parent = native_parent;
        self.offset = 0;
        self.skipping = false;
        self.need_reset = true;
        self.initial_truncated = false;
    }

    /// Read at most one batch of complete newline-terminated lines.
    pub fn poll_frame(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut f = File::open(&self.file)?;
        let len = f.metadata()?.len();

        if len < self.offset {
            // File truncated or replaced.
            self.offset = 0;
            self.skipping = false;
            self.need_reset = true;
            self.initial_truncated = false;
        }
        if self.need_reset && self.offset == 0 && len > self.window {
            self.offset = len - self.window;
            self.skipping = true;
            self.initial_truncated = true;
        }
        if len == self.offset && !self.need_reset {
            return Ok(None);
        }

        let start_offset = self.offset;
        let to_read = (len - self.offset).min(self.batch_max as u64) as usize;
        let mut buf = vec![0u8; to_read];
        if to_read > 0 {
            f.seek(SeekFrom::Start(self.offset))?;
            f.read_exact(&mut buf)?;
        }

        let mut flags = 0u8;
        if self.need_reset {
            flags |= LOG_FLAG_RESET;
        }
        if self.initial_truncated {
            flags |= LOG_FLAG_TRUNCATED;
        }

        let mut lines_out = Vec::new();
        let mut consumed = 0usize;
        let mut truncated_line = false;

        if self.skipping {
            if let Some(nl) = memchr::memchr(b'\n', &buf) {
                consumed = nl + 1;
                self.skipping = false;
            } else {
                // Keep skipping until the next newline.
                self.offset += buf.len() as u64;
                if self.offset - start_offset >= self.max_line {
                    self.initial_truncated = true;
                }
                return Ok(None);
            }
        }

        if let Some(last_nl) = memchr::memrchr(b'\n', &buf[consumed..]) {
            let end = consumed + last_nl + 1;
            lines_out.extend_from_slice(&buf[consumed..end]);
            consumed = end;
        } else if buf.len() - consumed == self.batch_max {
            // Single line exceeds batch size: advance through it and flag truncation.
            let mut extra = vec![0u8; 64 * 1024];
            let mut scanned = buf.len() as u64;
            let mut found = false;
            while scanned < self.max_line {
                let n = f.read(&mut extra)?;
                if n == 0 {
                    break;
                }
                if let Some(nl) = memchr::memchr(b'\n', &extra[..n]) {
                    self.offset += scanned + (nl as u64) + 1;
                    found = true;
                    break;
                }
                scanned += n as u64;
            }
            if !found {
                self.offset += scanned;
                self.skipping = true;
            }
            truncated_line = true;
            flags |= LOG_FLAG_TRUNCATED;
        }

        if !truncated_line {
            self.offset += consumed as u64;
        }

        if lines_out.is_empty() && !self.need_reset && !truncated_line {
            return Ok(None);
        }
        self.need_reset = false;
        self.initial_truncated = false;
        let reset_parent = (flags & LOG_FLAG_RESET != 0).then_some(self.native_parent.as_str());
        encode_log_frame(flags, self.file_id, start_offset, reset_parent, &lines_out)
            .map(Some)
            .map_err(io::Error::other)
    }
}

/// Locate a native transcript file on Machine A when a `native_parent` ID is known.
/// For Antigravity CLI, `transcript_full.jsonl` is always preferred.
pub fn locate_native_log(tool: &str, native_parent: &str) -> Option<PathBuf> {
    if !valid_id(native_parent) {
        return None;
    }
    match tool {
        "claude" => claude_log(&crate::user_env::cli_config(tool)?, native_parent),
        "codex" => {
            let sessions = crate::user_env::cli_config(tool)?.join("sessions");
            find_codex_rollout(&sessions, native_parent, 5)
        }
        "agy" => {
            let root = crate::user_env::home()?.join(".antigravity");
            find_file_named(&root, "transcript_full.jsonl", 6)
                .filter(|p| p.to_string_lossy().contains(native_parent))
                .or_else(|| {
                    find_file_named(&root, "transcript.jsonl", 6)
                        .filter(|p| p.to_string_lossy().contains(native_parent))
                })
        }
        _ => None,
    }
}

/// 会话编号会拼进文件名，只放行不含路径成分的字符。
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

pub(super) fn claude_log(config: &Path, id: &str) -> Option<PathBuf> {
    valid_id(id)
        .then(|| find_file_named(&config.join("projects"), &format!("{id}.jsonl"), 4))
        .flatten()
}

fn find_file_named(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_file() && entry.file_name() == target {
            return Some(path);
        }
        if ft.is_dir()
            && let Some(found) = find_file_named(&path, target, depth - 1)
        {
            return Some(found);
        }
    }
    None
}

fn find_codex_rollout(dir: &Path, id: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_file() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("rollout-")
                && name.ends_with(".jsonl")
                && name.trim_end_matches(".jsonl").ends_with(id)
            {
                return Some(path);
            }
        } else if ft.is_dir()
            && let Some(found) = find_codex_rollout(&path, id, depth - 1)
        {
            return Some(found);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reset_frame_atomically_carries_native_parent() {
        let raw = encode_log_frame(
            LOG_FLAG_RESET | LOG_FLAG_TRUNCATED,
            42,
            100,
            Some("uuid-abc"),
            b"{\"a\":1}\n",
        )
        .unwrap();
        let dec = decode_log_frame(&raw).unwrap();
        assert_eq!(dec.flags, LOG_FLAG_RESET | LOG_FLAG_TRUNCATED);
        assert_eq!(dec.file_id, 42);
        assert_eq!(dec.offset, 100);
        assert_eq!(dec.reset_parent.as_deref(), Some("uuid-abc"));
        assert_eq!(dec.lines, b"{\"a\":1}\n");

        let inc = encode_log_frame(0, 42, 108, Some("ignored"), b"{\"b\":2}\n").unwrap();
        let dec2 = decode_log_frame(&inc).unwrap();
        assert_eq!(dec2.flags, 0);
        assert!(dec2.reset_parent.is_none());
    }

    #[test]
    fn tailer_emits_complete_lines_and_resets_on_truncation_or_switch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("log.jsonl");
        let mut f = File::create(&path).unwrap();
        write!(f, "{{\"n\":1}}\n{{\"n\":2}}").unwrap();
        f.flush().unwrap();

        let mut tailer = LogTailer::open(path.clone(), 1, "parent-1".into());
        let first = decode_log_frame(&tailer.poll_frame().unwrap().unwrap()).unwrap();
        assert_eq!(first.flags & LOG_FLAG_RESET, LOG_FLAG_RESET);
        assert_eq!(first.reset_parent.as_deref(), Some("parent-1"));
        assert_eq!(first.lines, b"{\"n\":1}\n");

        // Partial line must wait for trailing newline.
        assert!(tailer.poll_frame().unwrap().is_none());
        writeln!(f).unwrap();
        f.flush().unwrap();
        let second = decode_log_frame(&tailer.poll_frame().unwrap().unwrap()).unwrap();
        assert_eq!(second.flags, 0);
        assert_eq!(second.lines, b"{\"n\":2}\n");

        // Truncate triggers RESET.
        drop(f);
        fs::write(&path, "{\"n\":99}\n").unwrap();
        let reset = decode_log_frame(&tailer.poll_frame().unwrap().unwrap()).unwrap();
        assert_eq!(reset.flags & LOG_FLAG_RESET, LOG_FLAG_RESET);
        assert_eq!(reset.lines, b"{\"n\":99}\n");

        // Switching source carries new native_parent.
        tailer.switch_source(path, 2, "parent-2".into());
        let sw = decode_log_frame(&tailer.poll_frame().unwrap().unwrap()).unwrap();
        assert_eq!(sw.file_id, 2);
        assert_eq!(sw.reset_parent.as_deref(), Some("parent-2"));
    }
}
