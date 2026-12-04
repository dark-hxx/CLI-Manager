use super::{
    apply_codex_thread_name, apply_cursor_metadata_to_computation, catalog,
    codex_thread_name_index, collect_session_files_with_force, cursor_metadata_from_path, excerpt,
    get_or_scan_session_project, get_stats_aggregation_cache,
    grok_string_by_paths, grok_summary_value, is_codex_rollout_session_path, is_jsonl, kimi,
    looks_like_antigravity_transcript_file, looks_like_copilot_events_file,
    looks_like_cursor_agent_transcript_file, looks_like_grok_updates_file,
    looks_like_pi_session_file, now_millis, path_to_key, scan_session_combined,
    scan_session_detail, system_time_to_millis, wsl_session_fingerprint, CachedSessionComputation,
    HistoryIndexEntry, HistoryMessage, HistoryRoots, HistorySessionIndex, HistorySessionSummary,
    SessionFileFingerprint, SessionFileRef, SessionFilesCache, SessionProjectCache,
    SessionStatsScan, SessionSummaryScan, WslSessionFingerprintCache, HISTORY_SESSION_INDEX,
    HISTORY_SESSION_INDEX_TTL_MS, SESSION_FILES_CACHE, SESSION_FILES_TTL_MS, SESSION_PROJECT_CACHE,
    WSL_SESSION_FINGERPRINT_CACHE,
};
use chrono::DateTime;
use log::{debug, warn};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

// A single index is shared by background sync and interactive statistics.
static HISTORY_INDEX_REFRESH_LOCK: Mutex<()> = Mutex::new(());

#[path = "index_summary.rs"]
mod summary;
pub(super) use summary::{compact_index_stats, hydrate_index_entry_stats, index_usage_may_overlap,
    rescan_changed_index_entry};
#[path = "index_archive.rs"]
mod archive;
pub(super) use archive::visit_archived_index_entries;

#[cfg(test)]
#[path = "tests/index_memory.rs"]
mod memory_tests;

// 惰性初始化并返回会话项目元数据缓存锁。
pub(super) fn get_project_cache() -> &'static Mutex<SessionProjectCache> {
    SESSION_PROJECT_CACHE.get_or_init(|| Mutex::new(SessionProjectCache::default()))
}

// 惰性初始化并返回会话目录清单缓存锁。
pub(super) fn get_files_cache() -> &'static Mutex<SessionFilesCache> {
    SESSION_FILES_CACHE.get_or_init(|| Mutex::new(SessionFilesCache::default()))
}

// 惰性初始化并返回 WSL 文件指纹缓存锁。
pub(super) fn get_wsl_session_fingerprint_cache() -> &'static Mutex<WslSessionFingerprintCache> {
    WSL_SESSION_FINGERPRINT_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

// 惰性初始化并返回全局历史索引读写锁。
pub(super) fn get_history_index() -> &'static RwLock<HistorySessionIndex> {
    HISTORY_SESSION_INDEX.get_or_init(|| RwLock::new(HistorySessionIndex::default()))
}

// 标记目录 catalog 脏，并尽力清除各类内存缓存及持久化旧索引。
pub(crate) fn invalidate_history_caches() {
    catalog::mark_dirty();
    if let Ok(mut cache) = get_files_cache().lock() {
        cache.by_source.clear();
    }
    if let Ok(mut cache) = get_project_cache().lock() {
        cache.entries.clear();
    }
    super::antigravity::invalidate_workspace_cache();
    invalidate_history_stats_caches();
    if let Ok(mut cache) = get_wsl_session_fingerprint_cache().lock() {
        cache.clear();
    }
    if let Ok(mut index) = get_history_index().write() {
        *index = HistorySessionIndex::default();
    }
    clear_persisted_history_index();
}

// 清除已经完成的统计响应缓存。
pub(crate) fn invalidate_history_stats_caches() {
    if let Ok(mut cache) = get_stats_aggregation_cache().lock() {
        cache.entries.clear();
    }
}

// ===== 历史索引磁盘持久化 =====
// 内存索引（HISTORY_SESSION_INDEX）每次 App 启动后为空，首个 history_get_stats 必须
// 全量解析所有 JSONL（可能上千个），冷启动耗时不可接受。这里把 per-file 解析结果落盘，
// 重启后载入作为 build_history_index 的 previous，按 fingerprint 仅重解析变更文件。
// 14：Codex rollout 逐响应 token_usage_record 去重（用量改为只认累计 token_count 差分）。
// 旧快照里同一个文件的 input/output 被记两次且 cached_input_tokens 未归一化，
// 而快照复用只比对文件指纹——不改这个版本号，未再写入的旧会话会永远留着翻倍的用量。
// 16：Codex 编排嵌套工具的 item_completed 执行记录计入工具统计、读取 SKILL.md 计入 Skill，旧快照计数缺失。
// 17：Antigravity CLI 解析 PLANNER_RESPONSE Token/模型/趋势，并用 conversation_summaries.db 映射工作区；
// 另一分支同版本修复 Claude 本地命令注入块标题，带参斜杠命令显示为 "/命令 参数"。
// 18：合并两条分支的解析修复，使任一旧快照都重新计算。
// v19 keeps the v18 parser semantics, but persists summaries instead of two full event vectors.
pub(super) const HISTORY_INDEX_CACHE_VERSION: u32 = 19;
pub(super) const HISTORY_INDEX_CACHE_FILE: &str = "history-index-summary.json";
const V18_ARCHIVE_FILE: &str = "history-index-cache.json";

pub(super) static HISTORY_INDEX_CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
pub(super) static HISTORY_INDEX_DISK_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
// roots_key -> 已落盘的 generation，内容未变时跳过重复写盘。
pub(super) static HISTORY_INDEX_PERSISTED_GEN: OnceLock<Mutex<HashMap<String, u64>>> =
    OnceLock::new();

#[derive(Serialize, Deserialize)]
pub(super) struct PersistedHistoryIndex {
    pub(super) version: u32,
    pub(super) roots_key: String,
    pub(super) generation: u64,
    #[serde(deserialize_with = "summary::read_summary_entries")]
    pub(super) entries: Vec<HistoryIndexEntry>,
}

/// App 启动时注入 appLocalData 目录（见 lib.rs setup）。未设置时持久化静默关闭。
// 仅首次设置历史索引持久化目录，后续设置被忽略。
pub fn set_history_index_cache_dir(dir: PathBuf) {
    let _ = HISTORY_INDEX_CACHE_DIR.set(dir);
}

// 惰性初始化并返回持久化历史索引的磁盘访问互斥锁。
pub(super) fn history_index_disk_lock() -> &'static Mutex<()> {
    HISTORY_INDEX_DISK_LOCK.get_or_init(|| Mutex::new(()))
}

// 惰性初始化并返回已落盘 generation 映射锁。
pub(super) fn history_index_persisted_gen() -> &'static Mutex<HashMap<String, u64>> {
    HISTORY_INDEX_PERSISTED_GEN.get_or_init(|| Mutex::new(HashMap::new()))
}

// 在已配置缓存目录下构造历史索引文件路径。
pub(super) fn history_index_cache_file() -> Option<PathBuf> {
    HISTORY_INDEX_CACHE_DIR
        .get()
        .map(|dir| dir.join(HISTORY_INDEX_CACHE_FILE))
}

// 读取指定根目录键已落盘的 generation，锁失败返回空值。
pub(super) fn persisted_generation(roots_key: &str) -> Option<u64> {
    history_index_persisted_gen()
        .lock()
        .ok()
        .and_then(|map| map.get(roots_key).copied())
}

// 尽力记录指定根目录键的已落盘 generation。
pub(super) fn set_persisted_generation(roots_key: &str, generation: u64) {
    if let Ok(mut map) = history_index_persisted_gen().lock() {
        map.insert(roots_key.to_string(), generation);
    }
}

// 读取并校验持久化索引版本与根目录键，返回标为过期的可复用快照。
pub(super) fn load_persisted_history_index(roots: &HistoryRoots) -> Option<HistorySessionIndex> {
    let path = history_index_cache_file()?;
    let _guard = history_index_disk_lock().lock().ok()?;
    load_summary_at(&path, roots)
}

fn load_summary_at(path: &Path, roots: &HistoryRoots) -> Option<HistorySessionIndex> {
    // Keep the last v18 cache in place. It may be the only remaining copy of an
    // offline source's events. Never copy or rewrite it during normal refreshes.
    let migrating = !path.exists();
    let source = if migrating { path.with_file_name(V18_ARCHIVE_FILE) } else { path.to_owned() };
    let mut persisted = read_persisted_index(&source)?;
    let expected_version = if migrating { 18 } else { HISTORY_INDEX_CACHE_VERSION };
    if persisted.version != expected_version {
        return None;
    }
    let roots_key = roots.cache_key();
    if persisted.roots_key != roots_key {
        return None;
    }
    if !migrating {
        set_persisted_generation(&roots_key, persisted.generation);
    } else {
        persisted.version = HISTORY_INDEX_CACHE_VERSION;
        // The untouched v18 archive also allows recovery after a failed first migration.
        match write_persisted_index(path, &persisted) {
            Ok(()) => set_persisted_generation(&roots_key, persisted.generation),
            Err(err) => warn!("history index summary migration deferred: {err}"),
        }
    }
    let entries = persisted.entries;
    Some(HistorySessionIndex {
        roots: roots.clone(),
        entries,
        // refreshed_at=0 → 刷新逻辑视为已过期，会重建并按 fingerprint 复用磁盘 computed。
        refreshed_at: 0,
        generation: persisted.generation,
    })
}

fn read_persisted_index(path: &Path) -> Option<PersistedHistoryIndex> {
    serde_json::from_reader(BufReader::new(std::fs::File::open(path).ok()?)).ok()
}

fn write_persisted_index(path: &Path, persisted: &PersistedHistoryIndex) -> std::io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let result = (|| {
        let mut writer = BufWriter::new(std::fs::File::create(&tmp)?);
        serde_json::to_writer(&mut writer, persisted).map_err(std::io::Error::other)?;
        writer.flush()?;
        drop(writer);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

// generation 未变时跳过，否则以临时文件写入并重命名发布派生索引。
pub(super) fn save_persisted_history_index(index: &HistorySessionIndex) {
    let Some(path) = history_index_cache_file() else {
        return;
    };
    let roots_key = index.roots.cache_key();
    // 内容（generation）未变则跳过写盘。
    if persisted_generation(&roots_key) == Some(index.generation) {
        return;
    }
    let persisted = PersistedHistoryIndex {
        version: HISTORY_INDEX_CACHE_VERSION,
        roots_key: roots_key.clone(),
        generation: index.generation,
        entries: index.entries.clone(),
    };
    let Ok(_guard) = history_index_disk_lock().lock() else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    // 临时文件 + rename，避免崩溃时残留半截损坏文件。
    if write_persisted_index(&path, &persisted).is_ok() {
        set_persisted_generation(&roots_key, index.generation);
    }
}

// 清空落盘代次记录并尽力删除已配置的派生索引文件。
pub(super) fn clear_persisted_history_index() {
    if let Ok(mut map) = history_index_persisted_gen().lock() {
        map.clear();
    }
    if let Some(path) = history_index_cache_file() {
        let _guard = history_index_disk_lock().lock();
        // Explicit invalidation (including deletion/edit) must not revive old entries.
        let _ = std::fs::remove_file(path.with_file_name(V18_ARCHIVE_FILE));
        let _ = std::fs::remove_file(&path);
    }
}

// 按非强制刷新规则取得历史索引并返回条目。
pub(super) fn refresh_history_index(roots: &HistoryRoots) -> Vec<HistoryIndexEntry> {
    refresh_history_index_snapshot(roots, false).entries
}

// 复用有效内存索引，或结合旧内存及磁盘快照重建、发布并持久化索引。
pub(super) fn refresh_history_index_snapshot(
    roots: &HistoryRoots,
    force: bool,
) -> HistorySessionIndex {
    let _refresh = HISTORY_INDEX_REFRESH_LOCK
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let now = now_millis();
    if !force {
        if let Ok(index) = get_history_index().read() {
            if index.roots.eq(roots)
                && index.refreshed_at > 0
                && now - index.refreshed_at < HISTORY_SESSION_INDEX_TTL_MS
            {
                return index.clone();
            }
        }
    }

    let mut previous = get_history_index()
        .read()
        .ok()
        .filter(|index| index.roots.eq(roots) && index.refreshed_at > 0)
        .map(|index| index.clone());
    // 冷启动（内存索引为空）时从磁盘载入，使 build 按 fingerprint 复用已解析结果，
    // 仅重解析变更/新增文件，避免每次重启全量解析全部 JSONL。
    if previous.is_none() {
        previous = load_persisted_history_index(roots);
    }
    let next = build_history_index(now, roots, previous, force);

    if let Ok(mut index) = get_history_index().write() {
        *index = next.clone();
    }
    save_persisted_history_index(&next);

    next
}

// 非强制统计优先复用同范围内存或磁盘快照，缺失时才刷新。
pub(super) fn history_index_snapshot_for_stats(
    roots: &HistoryRoots,
    force: bool,
) -> HistorySessionIndex {
    if force {
        return refresh_history_index_snapshot(roots, true);
    }
    if let Ok(index) = get_history_index().read() {
        if index.roots.eq(roots) && index.refreshed_at > 0 {
            return index.clone();
        }
    }
    if let Some(persisted) = load_persisted_history_index(roots) {
        return persisted;
    }
    refresh_history_index_snapshot(roots, false)
}

// 按文件指纹复用旧扫描，并行解析未命中条目，再按身份指纹变化更新代次。
pub(super) fn build_history_index(
    now: i64,
    roots: &HistoryRoots,
    previous: Option<HistorySessionIndex>,
    force_file_scan: bool,
) -> HistorySessionIndex {
    let codex_thread_names = codex_thread_name_index(roots);
    let mut previous_entries: HashMap<String, HistoryIndexEntry> = previous
        .as_ref()
        .map(|index| {
            index
                .entries
                .iter()
                .cloned()
                .map(|entry| (path_to_key(&entry.file_ref.path), entry))
                .collect()
        })
        .unwrap_or_default();
    let previous_generation = previous.as_ref().map(|index| index.generation).unwrap_or(0);
    let files = collect_session_files_with_force(None, roots, force_file_scan);
    let mut entries: Vec<Option<HistoryIndexEntry>> = Vec::with_capacity(files.len());
    let mut pending: Vec<(usize, SessionFileRef, SessionFileFingerprint)> = Vec::new();

    for file_ref in files {
        let path_key = path_to_key(&file_ref.path);
        let fingerprint = session_file_fingerprint(&file_ref.path);
        if let Some(mut existing) = previous_entries.remove(&path_key) {
            if existing.file_ref.source == file_ref.source
                && existing.file_ref.project_key == file_ref.project_key
                && can_reuse_session_scan(existing.fingerprint, fingerprint)
            {
                existing.file_ref = file_ref;
                existing.fingerprint = fingerprint;
                if existing.file_ref.source == "cursor" {
                    if let Some(metadata) = cursor_metadata_from_path(&existing.file_ref.path) {
                        apply_cursor_metadata_to_computation(&mut existing.computed, &metadata);
                    }
                } else {
                    existing.computed.created_at = fingerprint.created_at;
                    existing.computed.updated_at = fingerprint.updated_at;
                }
                apply_codex_thread_name(
                    &existing.file_ref,
                    &codex_thread_names,
                    &mut existing.computed,
                );
                entries.push(Some(existing));
                continue;
            }
        }

        pending.push((entries.len(), file_ref, fingerprint));
        entries.push(None);
    }

    // 缓存未命中的文件需要全量解析（CPU+IO 密集），按核数并行扫描；
    // 首次构建索引时可能有上千个 jsonl，串行耗时不可接受。
    if !pending.is_empty() {
        let worker_count = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .min(4)
            .min(pending.len());
        let next_job = AtomicUsize::new(0);
        let scanned: Mutex<Vec<(usize, HistoryIndexEntry)>> =
            Mutex::new(Vec::with_capacity(pending.len()));
        std::thread::scope(|scope| {
            for _ in 0..worker_count {
                scope.spawn(|| loop {
                    let job = next_job.fetch_add(1, Ordering::Relaxed);
                    let Some((slot, file_ref, fingerprint)) = pending.get(job) else {
                        break;
                    };
                    let mut computed = scan_session_computation(
                        &file_ref.path,
                        fingerprint.created_at,
                        fingerprint.updated_at,
                    );
                    compact_index_stats(Arc::make_mut(&mut computed.stats));
                    apply_codex_thread_name(file_ref, &codex_thread_names, &mut computed);
                    let entry = HistoryIndexEntry {
                        file_ref: file_ref.clone(),
                        fingerprint: *fingerprint,
                        computed,
                    };
                    if let Ok(mut scanned) = scanned.lock() {
                        scanned.push((*slot, entry));
                    }
                });
            }
        });
        for (slot, entry) in scanned.into_inner().unwrap_or_default() {
            entries[slot] = Some(entry);
        }
    }

    let mut entries: Vec<HistoryIndexEntry> = entries.into_iter().flatten().collect();

    entries.sort_by(|a, b| b.computed.updated_at.cmp(&a.computed.updated_at));

    let changed = previous
        .as_ref()
        .map(|previous| !history_index_entries_match(&previous.entries, &entries))
        .unwrap_or(true);
    let generation = if changed {
        previous_generation.saturating_add(1)
    } else {
        previous_generation
    };

    HistorySessionIndex {
        roots: roots.clone(),
        entries,
        refreshed_at: now,
        generation,
    }
}

// 比较两组条目的路径、来源、项目键和指纹，不比较解析内容或顺序。
pub(super) fn history_index_entries_match(
    previous: &[HistoryIndexEntry],
    next: &[HistoryIndexEntry],
) -> bool {
    if previous.len() != next.len() {
        return false;
    }

    let previous_by_path: HashMap<String, (&str, &str, SessionFileFingerprint)> = previous
        .iter()
        .map(|entry| {
            (
                path_to_key(&entry.file_ref.path),
                (
                    entry.file_ref.source.as_str(),
                    entry.file_ref.project_key.as_str(),
                    entry.fingerprint,
                ),
            )
        })
        .collect();

    next.iter().all(|entry| {
        let path_key = path_to_key(&entry.file_ref.path);
        previous_by_path
            .get(&path_key)
            .map(|(source, project_key, fingerprint)| {
                *source == entry.file_ref.source.as_str()
                    && *project_key == entry.file_ref.project_key.as_str()
                    && *fingerprint == entry.fingerprint
            })
            .unwrap_or(false)
    })
}

// 仅比较修改时间与大小判断扫描结果是否可复用。
pub(super) fn can_reuse_session_scan(
    previous: SessionFileFingerprint,
    current: SessionFileFingerprint,
) -> bool {
    previous.updated_at == current.updated_at && previous.size == current.size
}

// WSL 优先使用有效缓存或 stat，本地读取文件大小及创建修改时间。
pub(crate) fn session_file_fingerprint(path: &Path) -> SessionFileFingerprint {
    let path_str = path.to_string_lossy();
    if crate::wsl::is_wsl_config_dir(&path_str) {
        if let Ok(cache) = get_wsl_session_fingerprint_cache().lock() {
            if let Some(entry) = cache.get(&path_to_key(path)) {
                if now_millis() - entry.cached_at < SESSION_FILES_TTL_MS {
                    debug!(
                        "[wsl] fingerprint cache hit: path={} age_ms={}",
                        path_str,
                        now_millis().saturating_sub(entry.cached_at)
                    );
                    return entry.fingerprint;
                }
            }
        }
        if let Some((distro, linux_path)) = crate::wsl::parse_wsl_unc_path(&path_str) {
            debug!("[wsl] fingerprint 使用 wsl stat: distro={distro} path={linux_path}");
            return wsl_session_fingerprint(&linux_path, &distro);
        }
        warn!("[wsl] fingerprint 解析 WSL UNC 失败: {path_str}, 回退 fs::metadata");
    }

    let metadata = fs::metadata(path).ok();
    let updated_at = metadata
        .as_ref()
        .and_then(|m| m.modified().ok())
        .map(system_time_to_millis)
        .unwrap_or(0);
    let created_at = metadata
        .as_ref()
        .and_then(|m| m.created().ok())
        .map(system_time_to_millis)
        .unwrap_or(updated_at);
    let size = metadata.as_ref().map(|m| m.len()).unwrap_or(0);

    SessionFileFingerprint {
        created_at,
        updated_at,
        size,
    }
}

// 组合扫描结果与来源路径为会话摘要，并补充缓存或扫描得到的 cwd。
pub(super) fn summary_from_computation(
    file_ref: &SessionFileRef,
    computed: &CachedSessionComputation,
) -> HistorySessionSummary {
    HistorySessionSummary {
        file_size: None,
        session_id: computed.session_id.clone(),
        parent_session_id: computed.parent_session_id.clone(),
        source: file_ref.source.clone(),
        project_key: file_ref.project_key.clone(),
        title: computed.title.clone(),
        file_path: file_ref.path.to_string_lossy().to_string(),
        cwd: get_or_scan_session_project(&file_ref.path).cwd,
        created_at: computed.created_at,
        updated_at: computed.updated_at,
        message_count: computed.message_count,
        branch: computed.branch.clone(),
    }
}

// 扫描摘要与统计并整理为可缓存的会话计算结果。
pub(super) fn scan_session_computation(
    path: &Path,
    created_at: i64,
    updated_at: i64,
) -> CachedSessionComputation {
    let (summary_scan, stats) = scan_session_combined(path);
    build_session_computation(path, created_at, updated_at, summary_scan, stats)
}

/// 单遍同时取得 computation 与完整消息列表，供 detail 复用同一次读取与解析。
// 扫描摘要、统计及消息，返回计算结果并保留同次读取的消息列表。
pub(super) fn scan_session_computation_with_messages(
    path: &Path,
    created_at: i64,
    updated_at: i64,
) -> (CachedSessionComputation, Vec<HistoryMessage>) {
    let (summary_scan, stats, messages) = scan_session_detail(path);
    (
        build_session_computation(path, created_at, updated_at, summary_scan, stats),
        messages,
    )
}

// 按来源确定会话身份与标题时间回退，并补充 Cursor、Grok 或 Kimi 元数据。
pub(super) fn build_session_computation(
    path: &Path,
    created_at: i64,
    updated_at: i64,
    summary_scan: SessionSummaryScan,
    stats: SessionStatsScan,
) -> CachedSessionComputation {
    let computed_created_at = summary_scan.first_timestamp_ms.unwrap_or(created_at);
    let computed_updated_at = summary_scan.last_timestamp_ms.unwrap_or(updated_at);
    let is_cursor_transcript = looks_like_cursor_agent_transcript_file(path);
    let cursor_metadata = if is_cursor_transcript {
        cursor_metadata_from_path(path)
    } else {
        None
    };
    let fallback_session_id = path
        .file_stem()
        .map(|v| v.to_string_lossy().to_string())
        .unwrap_or_else(|| "unknown-session".to_string());
    let session_id = if is_codex_rollout_session_path(path)
        || looks_like_copilot_events_file(path)
        || looks_like_antigravity_transcript_file(path)
        || looks_like_grok_updates_file(path)
        || kimi::looks_like_kimi_main_wire(path)
        || looks_like_pi_session_file(path)
        || is_cursor_transcript
        || !is_jsonl(path)
    {
        summary_scan
            .session_id
            .clone()
            .unwrap_or_else(|| fallback_session_id.clone())
    } else {
        fallback_session_id
    };
    let title = summary_scan
        .first_user_message
        .or(summary_scan.first_message)
        .map(|text| excerpt(&text, 80))
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| session_id.clone());

    let mut computed = CachedSessionComputation {
        created_at: computed_created_at,
        updated_at: computed_updated_at.max(computed_created_at),
        session_id,
        parent_session_id: summary_scan.parent_session_id,
        title,
        message_count: summary_scan.message_count,
        branch: summary_scan.branch,
        stats: Arc::new(stats),
    };
    if let Some(metadata) = cursor_metadata {
        apply_cursor_metadata_to_computation(&mut computed, &metadata);
    }
    if looks_like_grok_updates_file(path) {
        apply_grok_summary_metadata(path, &mut computed);
    }
    if kimi::looks_like_kimi_main_wire(path) {
        kimi::apply_kimi_state_metadata(path, &mut computed);
    }
    computed
}

/// Enrich list/detail summary fields from Grok `summary.json` so the history list
/// shows title, message count, timestamps, and branch instead of sparse parser-only data.
// 用 Grok 摘要覆盖有效标题、扩展计数和时间，并填补缺失模型。
pub(super) fn apply_grok_summary_metadata(path: &Path, computed: &mut CachedSessionComputation) {
    let Some(summary) = grok_summary_value(path) else {
        return;
    };

    if let Some(title) = grok_string_by_paths(
        &summary,
        &[&["generated_title"], &["session_summary"], &["title"]],
    ) {
        let trimmed = title.trim();
        if !trimmed.is_empty()
            && (computed.title.is_empty()
                || computed.title == computed.session_id
                || computed.title.chars().count() < 4)
        {
            computed.title = excerpt(trimmed, 80);
        } else if !trimmed.is_empty() {
            // Prefer Grok's generated title when available (more readable than first user chunk).
            computed.title = excerpt(trimmed, 80);
        }
    }

    let summary_message_count = summary
        .get("num_chat_messages")
        .and_then(Value::as_u64)
        .or_else(|| summary.get("num_messages").and_then(Value::as_u64))
        .map(|value| value as usize)
        .unwrap_or(0);
    if summary_message_count > computed.message_count {
        computed.message_count = summary_message_count;
    }

    if let Some(branch) = grok_string_by_paths(&summary, &[&["head_branch"], &["branch"]]) {
        let trimmed = branch.trim();
        if !trimmed.is_empty() {
            computed.branch = Some(trimmed.to_string());
        }
    }

    if let Some(created) = grok_summary_timestamp_ms(&summary, &["created_at", "createdAt"]) {
        // Prefer summary creation time when file mtime is missing or later noise.
        if computed.created_at <= 0 || created < computed.created_at {
            computed.created_at = created;
        }
    }
    if let Some(updated) =
        grok_summary_timestamp_ms(&summary, &["last_active_at", "updated_at", "updatedAt"])
    {
        if updated > computed.updated_at {
            computed.updated_at = updated;
        }
    }

    if let Some(model) = grok_string_by_paths(
        &summary,
        &[&["current_model_id"], &["model"], &["selectedModel"]],
    ) {
        if computed.stats.current_model.is_none() {
            Arc::make_mut(&mut computed.stats).current_model = Some(model.clone());
        }
        if computed.stats.dominant_model.is_none() {
            Arc::make_mut(&mut computed.stats).dominant_model = Some(model);
        }
    }
}

// 按键顺序读取正整数毫秒时间或 RFC3339 字符串。
pub(super) fn grok_summary_timestamp_ms(summary: &Value, keys: &[&str]) -> Option<i64> {
    for key in keys {
        if let Some(value) = summary.get(*key) {
            if let Some(ms) = value.as_i64() {
                if ms > 0 {
                    return Some(ms);
                }
            }
            if let Some(text) = value.as_str() {
                if let Ok(parsed) = DateTime::parse_from_rfc3339(text.trim()) {
                    return Some(parsed.timestamp_millis());
                }
            }
        }
    }
    None
}
use std::fs;
