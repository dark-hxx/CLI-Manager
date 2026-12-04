//! Explicit A/B of backend index residency. Each measured mode gets a new OS process;
//! this does not launch the desktop app, use a real profile, or measure WebView2.
use super::super::super::{
    build_history_stats_response, resolve_stats_time_bounds, StatsRouteScope,
};
use super::super::*;
use serde_json::json;
use std::{collections::HashSet, fs::File, process::Command, time::Instant};

const FILES: usize = 24;
const EVENTS: usize = 5_000;
const MODE: &str = "CLI_MANAGER_TEST_INDEX_RESIDENCY_MODE";
const ROOT: &str = "CLI_MANAGER_TEST_INDEX_RESIDENCY_ROOT";

#[derive(Deserialize)]
struct FullV18 {
    entries: Vec<HistoryIndexEntry>,
}

// Create the same pre-change serialized shape from real parsed, synthetic transcripts.
// Only the setup child ever holds serialization temporaries.
fn prepare(dir: &Path) {
    let legacy = dir.join("v18.json");
    let mut out = BufWriter::new(File::create(&legacy).unwrap());
    out.write_all(br#"{"version":18,"roots_key":"fixture","generation":1,"entries":["#)
        .unwrap();
    for n in 0..FILES {
        let path = dir.join(format!("test-{n}.jsonl"));
        let stamp = format!("2025-01-{:02}T12:00:00Z", n + 1);
        let mut raw = BufWriter::new(File::create(&path).unwrap());
        for i in 0..EVENTS {
            let line = json!({"type":"assistant","sessionId":format!("session-{n}"),
                "timestamp":stamp,"cwd":dir,"requestId":format!("r-{n}-{i}"),
                "message":{"id":format!("m-{n}-{i}"),"role":"assistant","model":"claude-sonnet-4-5",
                    "content":[{"type":"text","text":"test reply"}],
                    "usage":{"input_tokens":2,"output_tokens":3}}});
            writeln!(raw, "{line}").unwrap();
        }
        raw.flush().unwrap();
        drop(raw);
        let fingerprint = session_file_fingerprint(&path);
        let computed =
            scan_session_computation(&path, fingerprint.created_at, fingerprint.updated_at);
        assert_eq!(computed.stats.usage_events.len(), EVENTS);
        assert_eq!(computed.stats.token_trend.len(), EVENTS);
        let entry = HistoryIndexEntry {
            file_ref: SessionFileRef {
                source: "claude".into(),
                project_key: "fixture".into(),
                path,
            },
            fingerprint,
            computed,
        };
        if n > 0 {
            out.write_all(b",").unwrap();
        }
        let mut val = serde_json::to_value(&entry).unwrap();
        // Do not back-port metadata introduced after v18 into the baseline fixture.
        val["computed"]["stats"]
            .as_object_mut()
            .unwrap()
            .retain(|k, _| {
                matches!(
                    k.as_str(),
                    "input_tokens"
                        | "output_tokens"
                        | "cache_read_tokens"
                        | "cache_creation_tokens"
                        | "total_cost_usd"
                        | "unpriced_tokens"
                        | "dominant_model"
                        | "current_model"
                        | "model_usage"
                        | "context_window"
                        | "last_context_tokens"
                        | "reasoning_effort"
                        | "token_trend"
                        | "usage_events"
                        | "tool_call_count"
                        | "mcp_calls"
                        | "skill_calls"
                        | "builtin_calls"
                )
            });
        serde_json::to_writer(&mut out, &val).unwrap();
    }
    out.write_all(b"]}").unwrap();
    out.flush().unwrap();
}

fn mark(mode: &str, stage: &str, since: Instant) {
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX,
    };
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    m.cb = std::mem::size_of_val(&m) as u32;
    assert_ne!(
        unsafe {
            GetProcessMemoryInfo(
                GetCurrentProcess(),
                (&mut m as *mut PROCESS_MEMORY_COUNTERS_EX).cast(),
                m.cb,
            )
        },
        0
    );
    println!(
        "INDEX_RESIDENCY mode={mode} stage={stage} ws={} private={} peak_ws={} elapsed_ms={}",
        m.WorkingSetSize,
        m.PrivateUsage,
        m.PeakWorkingSetSize,
        since.elapsed().as_millis()
    );
}

fn measure(dir: &Path, mode: &str) {
    let begin = Instant::now();
    let legacy = dir.join("v18.json");
    let current = dir.join("summary.json");
    mark(mode, "baseline", begin);
    let entries = match mode {
        "full" => {
            // v18's exact reader: buffered serde with ordinary Vec entries.
            let index: FullV18 =
                serde_json::from_reader(BufReader::new(File::open(&legacy).unwrap())).unwrap();
            index.entries
        }
        "migrate" => {
            let mut index = read_persisted_index(&legacy).unwrap();
            index.version = HISTORY_INDEX_CACHE_VERSION;
            write_persisted_index(&current, &index).unwrap();
            println!(
                "INDEX_SIZE full={} summary={}",
                legacy.metadata().unwrap().len(),
                current.metadata().unwrap().len()
            );
            index.entries
        }
        "summary" => read_persisted_index(&current).unwrap().entries,
        _ => panic!("unknown mode"),
    };
    assert_eq!(entries.len(), FILES);
    assert_eq!(
        entries
            .iter()
            .map(|e| e.computed.stats.usage_events.len())
            .sum::<usize>(),
        if mode == "full" { FILES * EVENTS } else { 0 }
    );
    assert_eq!(
        entries
            .iter()
            .map(|e| e.computed.stats.token_trend.len())
            .sum::<usize>(),
        if mode == "full" { FILES * EVENTS } else { 0 }
    );
    mark(mode, "cold_index", begin);

    let list: Vec<_> = entries
        .iter()
        .map(|e| summary_from_computation(&e.file_ref, &e.computed))
        .collect();
    assert_eq!(
        list.iter().map(|s| s.message_count).sum::<usize>(),
        FILES * EVENTS
    );
    mark(mode, "list", begin);
    let entry = entries.last().unwrap();
    let (detail, messages) = scan_session_computation_with_messages(
        &entry.file_ref.path,
        entry.fingerprint.created_at,
        entry.fingerprint.updated_at,
    );
    assert_eq!(messages.len(), EVENTS);
    assert_eq!(detail.stats.token_trend.len(), EVENTS);
    assert_eq!(detail.stats.input_tokens, 2 * EVENTS as u64);
    mark(mode, "one_detail", begin);
    drop((detail, messages, list));

    use super::super::super::stats::build_legacy_stats_days;
    let start = chrono::DateTime::parse_from_rfc3339("2025-01-18T00:00:00Z")
        .unwrap()
        .timestamp_millis();
    let bounds =
        resolve_stats_time_bounds(None, Some(start), Some(start + 7 * 86_400_000 - 1)).unwrap();
    let days = build_legacy_stats_days(
        entries.clone(),
        Some("claude"),
        None,
        &[],
        bounds,
        &HashSet::new(),
        &mut StatsRouteScope::default(),
    )
    .unwrap();
    let response = build_history_stats_response(&days, bounds);
    assert_eq!(response.total_sessions, 7);
    assert_eq!(response.total_messages, 7 * EVENTS);
    assert_eq!(response.total_input_tokens, 7 * EVENTS as u64 * 2);
    assert_eq!(response.total_output_tokens, 7 * EVENTS as u64 * 3);
    mark(mode, "seven_days", begin);
    drop((response, days));
    mark(mode, "after_drop", begin);
    std::hint::black_box(&entries);
}

#[test]
#[ignore = "explicit Windows A/B; subprocesses and substantial temporary synthetic transcripts"]
fn isolated_history_index_residency() {
    if let Ok(mode) = std::env::var(MODE) {
        let root = PathBuf::from(std::env::var_os(ROOT).unwrap());
        if mode == "prepare" {
            prepare(&root)
        } else {
            measure(&root, &mode)
        }
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    for mode in ["prepare", "full", "migrate", "summary"] {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "isolated_history_index_residency",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(MODE, mode)
            .env(ROOT, tmp.path())
            .env("USERPROFILE", tmp.path())
            .env("HOME", tmp.path())
            .env("APPDATA", tmp.path())
            .env("LOCALAPPDATA", tmp.path())
            .output()
            .unwrap();
        print!("{}", String::from_utf8_lossy(&output.stdout));
        assert!(
            output.status.success(),
            "child {mode}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Optional cold-load attribution on an explicitly supplied v18 index, in two
/// separately launched processes. Never migrate in place, navigate, or read
/// any referenced transcript. The caller checks file identity between runs.
#[test]
#[ignore = "explicit read-only Windows index sample; requires an opt-in path and mode"]
fn isolated_readonly_index_cold_load() {
    let Some(input) = std::env::var_os("CLI_MANAGER_TEST_READONLY_V18_INDEX") else {
        return;
    };
    let mode = std::env::var(MODE).unwrap();
    let path = PathBuf::from(input);
    let size = path.metadata().unwrap().len();
    assert!(size <= 768 * 1024 * 1024);
    let begin = Instant::now();
    mark(&mode, "baseline", begin);
    let entries = match mode.as_str() {
        "full" => {
            serde_json::from_reader::<_, FullV18>(BufReader::new(File::open(&path).unwrap()))
                .unwrap()
                .entries
        }
        "migrate" => read_persisted_index(&path).unwrap().entries,
        _ => panic!("unsupported measurement mode"),
    };
    let sum =
        |f: fn(&SessionStatsScan) -> u64| entries.iter().map(|e| f(&e.computed.stats)).sum::<u64>();
    println!("READONLY_INDEX mode={mode} bytes={size} entries={} input={} output={} retained_events={} retained_points={}",
        entries.len(), sum(|s|s.input_tokens), sum(|s|s.output_tokens), sum(|s|s.usage_events.len() as u64), sum(|s|s.token_trend.len() as u64));
    mark(&mode, "cold_index", begin);
    std::hint::black_box(entries);
}
