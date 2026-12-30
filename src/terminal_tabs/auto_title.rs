//! 从 Claude Code、Codex 与 Antigravity CLI 的原生会话记录只读提取对话标题，
//! 自动更新终端标签显示。所有磁盘、SQLite 与 WSL 读取都在后台执行器完成。
use crate::{
    cli,
    conversation::locate,
    files::is_link,
    local_fs::local_drive_metadata,
    model::Tool,
    subagents::Source,
    workspace::Workspace,
};
use gpui::Context;
use serde_json::Value;
use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

const MAX_TITLE_CHARS: usize = 64;
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;
const HEAD_SCAN_BYTES: u64 = 2 * 1024 * 1024;
const TAIL_SCAN_BYTES: u64 = 8 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 256 * 1024;
const PAUSED_POLL: Duration = Duration::from_secs(2);
const VISIBLE_EMPTY_POLL: Duration = Duration::from_millis(1500);
const VISIBLE_READY_POLL: Duration = Duration::from_secs(3);
const HIDDEN_POLL: Duration = Duration::from_secs(4);
#[cfg(windows)]
const WSL_AGY_MIN_INTERVAL: Duration = Duration::from_secs(4);
#[cfg(windows)]
const AGY_WSL_PY: &str = "import sqlite3, sys, urllib.parse\n\
path, cid = sys.argv[1], sys.argv[2]\n\
uri = 'file:' + urllib.parse.quote(path, safe='/') + '?mode=ro'\n\
conn = sqlite3.connect(uri, uri=True, timeout=0.1)\n\
try:\n\
    cur = conn.execute(\"SELECT substr(title,1,256) FROM conversation_summaries WHERE conversation_id=? AND title<>'' LIMIT 1\", (cid,))\n\
    row = cur.fetchone()\n\
    if row and row[0]:\n\
        sys.stdout.buffer.write(str(row[0]).encode('utf-8'))\n\
finally:\n\
    conn.close()\n";

fn supported(tool: Tool) -> bool {
    matches!(tool, Tool::Claude | Tool::Codex | Tool::Agy)
}

fn sanitize(raw: &str) -> Option<String> {
    let mut out = String::new();
    let mut pending_space = false;
    for ch in raw.chars() {
        if matches!(ch, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            continue;
        }
        if ch.is_whitespace() {
            if !out.is_empty() {
                pending_space = true;
            }
            continue;
        }
        if ch.is_control() {
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
        if out.chars().count() >= MAX_TITLE_CHARS {
            break;
        }
    }
    let trimmed = out.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

type FileMeta = (u64, Option<SystemTime>);

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stamp {
    main: Option<FileMeta>,
    wal: Option<FileMeta>,
}

fn metadata_for(path: &Path) -> Option<fs::Metadata> {
    if crate::wsl::unc(path).is_some() {
        crate::wsl::metadata(path)
    } else {
        local_drive_metadata(path)
    }
}

fn file_meta(path: &Path) -> Option<FileMeta> {
    let meta = metadata_for(path)?;
    if !meta.is_file() || is_link(&meta) {
        return None;
    }
    Some((meta.len(), meta.modified().ok()))
}

fn wal_path(path: &Path) -> PathBuf {
    let mut raw = path.as_os_str().to_owned();
    raw.push("-wal");
    PathBuf::from(raw)
}

fn file_stamp(path: &Path, include_wal: bool) -> Stamp {
    Stamp {
        main: file_meta(path),
        wal: include_wal.then(|| file_meta(&wal_path(path))).flatten(),
    }
}

#[derive(Default)]
struct Cache {
    session: String,
    stamps: Vec<(PathBuf, bool, Stamp)>,
    title: Option<String>,
    #[cfg(windows)]
    last_wsl_check: Option<Instant>,
}

impl Cache {
    fn reset(&mut self, session: &str) {
        self.session.clear();
        self.session.push_str(session);
        self.stamps.clear();
        self.title = None;
        #[cfg(windows)]
        {
            self.last_wsl_check = None;
        }
    }

    fn matches(&self, session: &str) -> bool {
        self.session == session
            && !self.stamps.is_empty()
            && self
                .stamps
                .iter()
                .all(|(path, include_wal, old)| file_stamp(path, *include_wal) == *old)
    }

    fn store(&mut self, session: &str, stamps: Vec<(PathBuf, bool, Stamp)>, title: Option<String>) {
        self.session.clear();
        self.session.push_str(session);
        self.stamps = stamps;
        self.title = title;
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Lookup {
    Found(Option<String>),
    Unchanged,
    Error,
}

fn open_checked(path: &Path) -> io::Result<(File, u64)> {
    let is_wsl = crate::wsl::unc(path).is_some();
    if is_wsl {
        let meta = crate::wsl::metadata(path).ok_or(io::ErrorKind::NotFound)?;
        if !meta.is_file() || is_link(&meta) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let file = File::open(path)?;
        let opened = file.metadata()?;
        if !opened.is_file() || is_link(&opened) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        return Ok((file, opened.len()));
    }
    let meta = local_drive_metadata(path).ok_or(io::ErrorKind::NotFound)?;
    if !meta.is_file() || is_link(&meta) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    #[cfg(target_os = "macos")]
    let file = crate::platform::files::open_regular(path)?;
    #[cfg(not(target_os = "macos"))]
    let file = {
        let mut options = File::options();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        options.open(path)?
    };
    let opened = file.metadata()?;
    if !opened.is_file() || is_link(&opened) {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok((file, opened.len()))
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn read_bounded_line<R: BufRead>(reader: &mut R, buf: &mut Vec<u8>) -> io::Result<Option<bool>> {
    buf.clear();
    let mut overflow = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok((!buf.is_empty()).then_some(!overflow));
        }
        if let Some(pos) = chunk.iter().position(|&b| b == b'\n') {
            if !overflow && buf.len() + pos <= MAX_LINE_BYTES {
                buf.extend_from_slice(&chunk[..pos]);
            } else {
                overflow = true;
            }
            reader.consume(pos + 1);
            return Ok(Some(!overflow));
        }
        let n = chunk.len();
        if !overflow && buf.len() + n <= MAX_LINE_BYTES {
            buf.extend_from_slice(chunk);
        } else {
            overflow = true;
        }
        reader.consume(n);
    }
}

fn scan_jsonl(path: &Path, mut on_line: impl FnMut(&[u8])) -> io::Result<()> {
    let (mut file, len) = open_checked(path)?;
    let mut buf = Vec::new();
    if len <= MAX_FILE_BYTES {
        let mut reader = BufReader::new(file);
        while let Some(valid) = read_bounded_line(&mut reader, &mut buf)? {
            if valid && !buf.is_empty() {
                on_line(&buf);
            }
        }
        return Ok(());
    }
    // 超大文件只读头部与尾部，跳过截断处的不完整行。
    let mut head_bytes = 0u64;
    let mut head = BufReader::new(file.try_clone()?.take(HEAD_SCAN_BYTES));
    while let Some(valid) = read_bounded_line(&mut head, &mut buf)? {
        head_bytes += buf.len() as u64 + 1;
        if head_bytes < HEAD_SCAN_BYTES && valid && !buf.is_empty() {
            on_line(&buf);
        }
    }
    let tail_start = len.saturating_sub(TAIL_SCAN_BYTES);
    file.seek(SeekFrom::Start(tail_start))?;
    let mut tail = BufReader::new(file);
    // 丢弃 seek 落点可能切开的半行。
    let _ = read_bounded_line(&mut tail, &mut buf)?;
    while let Some(valid) = read_bounded_line(&mut tail, &mut buf)? {
        if valid && !buf.is_empty() {
            on_line(&buf);
        }
    }
    Ok(())
}

fn read_claude_title(source: &Source, cache: &mut Cache) -> Lookup {
    let file = if !source.file.as_os_str().is_empty() {
        source.file.clone()
    } else if let Some(found) =
        crate::subagents::locate_named(Tool::Claude, &source.root, &source.cwd, &source.parent)
    {
        found.file
    } else {
        return Lookup::Found(None);
    };
    if !file.starts_with(&source.root) {
        return Lookup::Found(None);
    }
    let stamp = file_stamp(&file, false);
    if stamp.main.is_none() {
        cache.store(&source.parent, vec![(file, false, stamp)], None);
        return Lookup::Found(None);
    }
    let mut custom_title = None;
    let mut ai_title = None;
    let mut summary = None;
    let res = scan_jsonl(&file, |line| {
        if !contains_bytes(line, b"custom-title")
            && !contains_bytes(line, b"ai-title")
            && !contains_bytes(line, b"summary")
        {
            return;
        }
        let Ok(row) = serde_json::from_slice::<Value>(line) else {
            return;
        };
        if let Some(sid) = row.get("sessionId").and_then(Value::as_str)
            && !sid.is_empty()
            && sid != source.parent
        {
            return;
        }
        match row.get("type").and_then(Value::as_str) {
            Some("custom-title") => {
                if let Some(t) = row.get("customTitle").and_then(Value::as_str).and_then(sanitize) {
                    custom_title = Some(t);
                }
            }
            Some("ai-title") => {
                if let Some(t) = row.get("aiTitle").and_then(Value::as_str).and_then(sanitize) {
                    ai_title = Some(t);
                }
            }
            Some("summary") => {
                if let Some(t) = row.get("summary").and_then(Value::as_str).and_then(sanitize) {
                    summary = Some(t);
                }
            }
            _ => {}
        }
    });
    match res {
        Ok(()) => {
            let title = custom_title.or(ai_title).or(summary);
            cache.store(&source.parent, vec![(file, false, stamp)], title.clone());
            Lookup::Found(title)
        }
        Err(_) => Lookup::Error,
    }
}

fn codex_homes(root: &Path, codex_profile: Option<&Path>) -> Vec<PathBuf> {
    let mut homes = Vec::new();
    let mut push_unique = |path: PathBuf| {
        if !homes.iter().any(|existing| existing == &path) {
            homes.push(path);
        }
    };
    if let Some(profile) = codex_profile.filter(|p| p.is_absolute()) {
        if let Some(meta) = local_drive_metadata(profile) {
            if meta.is_dir() {
                push_unique(profile.to_owned());
            } else if meta.is_file()
                && let Some(parent) = profile.parent()
            {
                push_unique(parent.to_owned());
            }
        } else if profile
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("toml"))
            && let Some(parent) = profile.parent()
        {
            push_unique(parent.to_owned());
        }
    }
    let home = if root.file_name() == Some(OsStr::new("sessions")) {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    push_unique(home.to_owned());
    homes
}

#[cfg(any(windows, target_os = "macos"))]
fn codex_state_dbs(home: &Path) -> Vec<PathBuf> {
    let mut dbs = Vec::new();
    for dir in [home.to_owned(), home.join("sqlite")] {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut numbered: Vec<(u64, PathBuf)> = Vec::new();
        for entry in entries.take(64).flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(OsStr::to_str) else {
                continue;
            };
            let Some(rest) = name.strip_prefix("state_") else {
                continue;
            };
            let Some(num) = rest.strip_suffix(".sqlite") else {
                continue;
            };
            if let Ok(version) = num.parse::<u64>()
                && local_drive_metadata(&path).is_some_and(|m| m.is_file() && !is_link(&m))
            {
                numbered.push((version, path));
            }
        }
        numbered.sort_by(|a, b| b.0.cmp(&a.0));
        dbs.extend(numbered.into_iter().map(|(_, p)| p));
    }
    dbs
}

fn read_codex_title(source: &Source, codex_profile: Option<&Path>, cache: &mut Cache) -> Lookup {
    let homes = codex_homes(&source.root, codex_profile);
    let mut stamps = Vec::new();
    let needle = source.parent.as_bytes();
    let mut had_error = false;
    for home in &homes {
        let index = home.join("session_index.jsonl");
        let stamp = file_stamp(&index, false);
        let exists = stamp.main.is_some();
        stamps.push((index.clone(), false, stamp));
        if !exists {
            continue;
        }
        let mut found = None;
        let res = scan_jsonl(&index, |line| {
            if !contains_bytes(line, needle) {
                return;
            }
            let Ok(row) = serde_json::from_slice::<Value>(line) else {
                return;
            };
            if row.get("id").and_then(Value::as_str) == Some(source.parent.as_str())
                && let Some(t) = row.get("thread_name").and_then(Value::as_str).and_then(sanitize)
            {
                found = Some(t);
            }
        });
        match res {
            Ok(()) => {
                if found.is_some() {
                    cache.store(&source.parent, stamps, found.clone());
                    return Lookup::Found(found);
                }
            }
            Err(_) => {
                had_error = true;
            }
        }
    }
    #[cfg(any(windows, target_os = "macos"))]
    for home in &homes {
        if crate::wsl::unc(home).is_some() {
            continue;
        }
        for db in codex_state_dbs(home) {
            let stamp = file_stamp(&db, true);
            stamps.push((db.clone(), true, stamp));
            match crate::session_history::codex_thread_name(&db, &source.parent) {
                Ok(Some(raw)) => {
                    let title = sanitize(&raw);
                    if title.is_some() {
                        cache.store(&source.parent, stamps, title.clone());
                        return Lookup::Found(title);
                    }
                }
                Ok(None) => {}
                Err(_) => {
                    had_error = true;
                }
            }
        }
    }
    if had_error {
        return Lookup::Error;
    }
    cache.store(&source.parent, stamps, None);
    Lookup::Found(None)
}

fn read_antigravity_title(source: &Source, cache: &mut Cache) -> Lookup {
    let db = source.root.join("conversation_summaries.db");
    #[cfg(windows)]
    if let Some((distro, linux_root)) = crate::wsl::unc(&source.root) {
        if !crate::session_history::valid_id(&source.parent) {
            return Lookup::Found(None);
        }
        let stamp = file_stamp(&db, true);
        if cache.last_wsl_check.is_some_and(|at| at.elapsed() < WSL_AGY_MIN_INTERVAL) {
            return Lookup::Unchanged;
        }
        let linux_db = format!("{}/conversation_summaries.db", linux_root.trim_end_matches('/'));
        let result = crate::wsl::run(
            Some(&distro),
            &["python3", "-I", "-c", AGY_WSL_PY, &linux_db, &source.parent],
            b"",
            1024,
            Duration::from_secs(2),
        );
        cache.last_wsl_check = Some(Instant::now());
        return match result {
            Ok(out) if out.code == Some(0) => {
                let title = String::from_utf8(out.bytes).ok().and_then(|s| sanitize(&s));
                cache.store(&source.parent, vec![(db, true, stamp)], title.clone());
                Lookup::Found(title)
            }
            _ => Lookup::Error,
        };
    }
    #[cfg(any(windows, target_os = "macos"))]
    {
        let stamp = file_stamp(&db, true);
        if stamp.main.is_none() {
            cache.store(&source.parent, vec![(db, true, stamp)], None);
            return Lookup::Found(None);
        }
        match crate::session_history::antigravity_title(&db, &source.parent) {
            Ok(raw) => {
                let title = raw.as_deref().and_then(sanitize);
                cache.store(&source.parent, vec![(db, true, stamp)], title.clone());
                Lookup::Found(title)
            }
            Err(_) => Lookup::Error,
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (db, cache);
        Lookup::Found(None)
    }
}

fn read_title(source: &Source, codex_profile: Option<&Path>, cache: &mut Cache) -> Lookup {
    if cache.session != source.parent {
        cache.reset(&source.parent);
    }
    if cache.matches(&source.parent) {
        return Lookup::Unchanged;
    }
    match source.tool {
        Tool::Claude => read_claude_title(source, cache),
        Tool::Codex => read_codex_title(source, codex_profile, cache),
        Tool::Agy => read_antigravity_title(source, cache),
        _ => Lookup::Found(None),
    }
}

fn now_ms() -> i64 {
    jiff::Timestamp::now().as_millisecond()
}

struct PollSnapshot {
    source: Option<Source>,
    clue: Option<locate::Clue>,
    codex_profile: Option<PathBuf>,
    live: bool,
    visible: bool,
}

impl Workspace {
    fn auto_title_snapshot(
        &self,
        id: u64,
        located: Option<&Source>,
        last_prompts: &mut Option<Vec<String>>,
        ticks: u64,
    ) -> Option<PollSnapshot> {
        let tab = self.tab(id)?;
        if tab.is_plugin() || !supported(tab.tool) {
            return None;
        }
        let tool = tab.tool;
        let live = tab.live();
        let visible = self.visible(id);
        let codex_profile = tab.session().and_then(|s| s.codex_profile.clone());
        let linked = self
            .agents
            .live_source(id)
            .cloned()
            .or_else(|| self.agents.pending_live_source(id).cloned())
            .or_else(|| self.chat_found_source(id))
            .or_else(|| tab.source().cloned());
        let source = linked.clone().or_else(|| located.cloned());
        let mut clue = None;
        if linked.is_none()
            && live
            && let Some(session) = tab.session().filter(|s| s.wsl.is_none() && !s.done())
            && let Some(root) = self.agent_root(id, tool)
            && let Some(cwd) = self.prefs.project(tab.project).map(|p| p.path.clone())
        {
            let prompts = cli::adapter(tool)
                .map(|cli| session.marked_lines(cli.marks(), 6))
                .unwrap_or_default();
            let prompts_changed = last_prompts.as_ref() != Some(&prompts);
            let retry_registry = tool == Tool::Claude && ticks.is_multiple_of(3);
            if located.is_none() || prompts_changed || retry_registry {
                *last_prompts = Some(prompts.clone());
                let since = now_ms()
                    - i64::try_from(session.started.elapsed().as_millis()).unwrap_or(0);
                let taken = self
                    .tabs
                    .iter()
                    .filter(|other| other.id != id && other.tool == tool)
                    .filter_map(|other| {
                        self.agents
                            .linked_source(other.id)
                            .map(|s| s.parent.clone())
                            .or_else(|| self.chat_found_source(other.id).map(|s| s.parent))
                            .or_else(|| other.auto_title_session.clone())
                    })
                    .collect();
                clue = Some(locate::Clue {
                    tool,
                    root,
                    cwd,
                    since,
                    process: session.root_process(),
                    prompts,
                    asked: None,
                    taken,
                    current: located.map(|s| s.parent.clone()),
                    left: Vec::new(),
                });
            }
        }
        Some(PollSnapshot {
            source,
            clue,
            codex_profile,
            live,
            visible,
        })
    }

    pub(crate) fn watch_auto_title(&self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        if tab.is_plugin() || !supported(tab.tool) || !tab.live() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let mut cache = Cache::default();
            let mut located: Option<Source> = None;
            let mut last_prompts: Option<Vec<String>> = None;
            let mut ticks = 0u64;
            loop {
                ticks = ticks.wrapping_add(1);
                let state = this.update(cx, |ui, _| {
                    let Some(tab) = ui.tab(id) else {
                        return None;
                    };
                    if tab.is_plugin() || !supported(tab.tool) {
                        return None;
                    }
                    if !ui.prefs.appearance.terminal.auto_tab_title || tab.title.is_some() {
                        return Some(Err(tab.live()));
                    }
                    ui.auto_title_snapshot(id, located.as_ref(), &mut last_prompts, ticks)
                        .map(Ok)
                });
                let snapshot = match state {
                    Ok(Some(Ok(snapshot))) => snapshot,
                    Ok(Some(Err(true))) => {
                        cx.background_executor().timer(PAUSED_POLL).await;
                        continue;
                    }
                    _ => break,
                };
                let (returned_cache, next_located, resolved, lookup) = cx
                    .background_executor()
                    .spawn(async move {
                        let mut next_located = None;
                        let mut resolved = snapshot.source;
                        if let Some(clue) = snapshot.clue
                            && let Some(found) = locate::find(&clue, || true)
                        {
                            next_located = Some(found.clone());
                            resolved = Some(found);
                        }
                        let lookup = resolved.as_ref().map(|source| {
                            read_title(source, snapshot.codex_profile.as_deref(), &mut cache)
                        });
                        (cache, next_located, resolved, lookup)
                    })
                    .await;
                cache = returned_cache;
                if next_located.is_some() {
                    located = next_located;
                }
                let has_title = match this.update(cx, |ui, cx| {
                    let Some(tab) = ui.tabs.iter_mut().find(|t| t.id == id) else {
                        return None;
                    };
                    if let (Some(source), Some(lookup)) = (resolved, lookup) {
                        let switched = tab.auto_title_session.as_deref() != Some(source.parent.as_str());
                        if switched {
                            tab.auto_title_session = Some(source.parent.clone());
                            tab.auto_title = match lookup {
                                Lookup::Found(title) => title,
                                Lookup::Unchanged | Lookup::Error => None,
                            };
                            cx.notify();
                        } else if let Lookup::Found(new_title) = lookup
                            && tab.auto_title != new_title
                        {
                            tab.auto_title = new_title;
                            cx.notify();
                        }
                    }
                    Some(tab.auto_title.is_some())
                }) {
                    Ok(Some(has_title)) => has_title,
                    _ => break,
                };
                if !snapshot.live {
                    break;
                }
                let pace = if !snapshot.visible {
                    HIDDEN_POLL
                } else if has_title {
                    VISIBLE_READY_POLL
                } else {
                    VISIBLE_EMPTY_POLL
                };
                cx.background_executor().timer(pace).await;
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sanitize_collapses_whitespace_strips_bidi_and_truncates() {
        assert_eq!(sanitize("  \r\n  "), None);
        assert_eq!(
            sanitize("Hello\n\t\u{202e}world\u{0007}   title"),
            Some("Hello world title".into())
        );
        let long = "测".repeat(80);
        assert_eq!(sanitize(&long).unwrap().chars().count(), MAX_TITLE_CHARS);
    }

    #[test]
    fn claude_prefers_custom_title_over_ai_title_and_summary() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join("sess-1.jsonl");
        let lines = [
            json!({"type":"summary","summary":"Summary title","sessionId":"sess-1"}),
            json!({"type":"ai-title","aiTitle":"AI generated","sessionId":"sess-1"}),
            json!({"type":"ai-title","aiTitle":"AI updated","sessionId":"sess-1"}),
            json!({"type":"custom-title","customTitle":"Other session","sessionId":"sess-2"}),
            json!({"type":"custom-title","customTitle":"User rename","sessionId":"sess-1"}),
        ];
        let body: String = lines.iter().map(|v| format!("{v}\n")).collect();
        fs::write(&file, body)?;

        let source = Source {
            tool: Tool::Claude,
            root: root.to_owned(),
            cwd: root.to_owned(),
            parent: "sess-1".into(),
            file: file.clone(),
        };
        let mut cache = Cache::default();
        assert_eq!(
            read_title(&source, None, &mut cache),
            Lookup::Found(Some("User rename".into()))
        );
        assert_eq!(read_title(&source, None, &mut cache), Lookup::Unchanged);

        // Append a new custom-title and verify cache invalidates.
        let mut appended = fs::read_to_string(&file)?;
        appended.push_str(&format!(
            "{}\n",
            json!({"type":"custom-title","customTitle":"Renamed again","sessionId":"sess-1"})
        ));
        fs::write(&file, appended)?;
        assert_eq!(
            read_title(&source, None, &mut cache),
            Lookup::Found(Some("Renamed again".into()))
        );
        Ok(())
    }

    #[test]
    fn claude_falls_back_to_ai_title_then_summary() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("sess-a.jsonl");
        fs::write(
            &file,
            format!(
                "{}\n{}\n",
                json!({"type":"summary","summary":"Old summary"}),
                json!({"type":"ai-title","aiTitle":"Auto title"})
            ),
        )?;
        let source = Source {
            tool: Tool::Claude,
            root: dir.path().to_owned(),
            cwd: dir.path().to_owned(),
            parent: "sess-a".into(),
            file,
        };
        let mut cache = Cache::default();
        assert_eq!(
            read_title(&source, None, &mut cache),
            Lookup::Found(Some("Auto title".into()))
        );
        Ok(())
    }

    #[test]
    fn codex_reads_latest_session_index_entry_and_ignores_others() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let sessions = dir.path().join("sessions");
        fs::create_dir_all(&sessions)?;
        let index = dir.path().join("session_index.jsonl");
        let lines = [
            json!({"id":"t-1","thread_name":"First title"}),
            json!({"id":"t-2","thread_name":"Other thread"}),
            json!({"id":"t-1","thread_name":"Updated title"}),
        ];
        fs::write(
            &index,
            lines.iter().map(|v| format!("{v}\n")).collect::<String>(),
        )?;
        let source = Source {
            tool: Tool::Codex,
            root: sessions,
            cwd: dir.path().to_owned(),
            parent: "t-1".into(),
            file: PathBuf::new(),
        };
        let mut cache = Cache::default();
        assert_eq!(
            read_title(&source, None, &mut cache),
            Lookup::Found(Some("Updated title".into()))
        );
        assert_eq!(read_title(&source, None, &mut cache), Lookup::Unchanged);
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn codex_falls_back_to_state_sqlite_name_column() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let sessions = dir.path().join("sessions");
        fs::create_dir_all(&sessions)?;
        let db = dir.path().join("state_5.sqlite");
        crate::sqlite::execute_batch_for_test(
            &db,
            "CREATE TABLE threads(id TEXT PRIMARY KEY, name TEXT, title TEXT NOT NULL);
             INSERT INTO threads VALUES ('t-9','回应问候','很长的首条用户消息原文');",
        )?;
        let source = Source {
            tool: Tool::Codex,
            root: sessions,
            cwd: dir.path().to_owned(),
            parent: "t-9".into(),
            file: PathBuf::new(),
        };
        let mut cache = Cache::default();
        assert_eq!(
            read_title(&source, None, &mut cache),
            Lookup::Found(Some("回应问候".into()))
        );
        assert_eq!(read_title(&source, None, &mut cache), Lookup::Unchanged);
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn antigravity_reads_summary_db_title_and_tracks_wal_stamp() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let db = dir.path().join("conversation_summaries.db");
        crate::sqlite::execute_batch_for_test(
            &db,
            "CREATE TABLE conversation_summaries(conversation_id TEXT PRIMARY KEY, title TEXT NOT NULL DEFAULT '');
             INSERT INTO conversation_summaries VALUES ('agy-1','调试标签自动重命名');",
        )?;
        let source = Source {
            tool: Tool::Agy,
            root: dir.path().to_owned(),
            cwd: dir.path().to_owned(),
            parent: "agy-1".into(),
            file: PathBuf::new(),
        };
        let mut cache = Cache::default();
        assert_eq!(
            read_title(&source, None, &mut cache),
            Lookup::Found(Some("调试标签自动重命名".into()))
        );
        assert_eq!(read_title(&source, None, &mut cache), Lookup::Unchanged);

        // Simulate WAL file appearing without touching main DB metadata.
        let wal = wal_path(&db);
        fs::write(&wal, b"wal-change")?;
        assert!(!cache.matches("agy-1"));
        Ok(())
    }
}
