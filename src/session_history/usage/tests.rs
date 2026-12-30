use super::*;
use serde_json::json;
use std::{fs, io::Write};

fn event(at: &str, input: u64, cached: u64, output: u64) -> String {
    json!({"type":"event_msg","timestamp":at,"payload":{"type":"token_count","info":{
        "total_token_usage":{"input_tokens":input,"output_tokens":output,"cached_input_tokens":cached,"total_tokens":input+output}
    }}}).to_string()
}

fn setup(root: &std::path::Path) -> anyhow::Result<(reader::Sources, std::path::PathBuf, Day)> {
    let path = root.join("sessions");
    fs::create_dir(&path)?;
    let mut sources = reader::Sources::default();
    sources.set(Tool::Codex, Some(path.clone()));
    let day = "2025-01-02T00:00:00Z".parse()?.."2025-01-03T00:00:00Z".parse()?;
    Ok((sources, path.join("rollout-test.jsonl"), day))
}

const BEFORE: &str = "2025-01-01T23:59:59Z";
const TODAY: &str = "2025-01-02T00:00:01Z";

#[test]
fn today_uses_new_length_when_second_rollout_grows_after_enumeration() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let (sources, path, day) = setup(dir.path())?;
    let second = path.with_file_name("rollout-second.jsonl");
    fs::write(&path, format!("{}\n", event(TODAY, 40, 10, 2)))?;
    fs::write(&second, format!("{}\n", event(BEFORE, 20, 10, 1)))?;
    let (files, _) = reader::price_files(&sources, &|| true);
    let mut f = fs::OpenOptions::new().append(true).open(second)?;
    writeln!(
        f,
        "{{\"timestamp\":\"{TODAY}\",\"ordinal\":22,\"type\":\"compacted\",\"payload\":\"{}\"}}",
        "x".repeat(2 * 1024 * 1024)
    )?;
    writeln!(f, "{}", event(TODAY, 25, 11, 3))?;
    drop(f);
    let report = scan_period(
        files.iter().map(|(t, f)| (*t, f, None)),
        &|| true,
        &day,
        true,
        None,
    );
    assert_eq!(report.counted, 2);
    assert_eq!(report.by_tool, [49, 0]);
    assert!(!report.partial);
    Ok(())
}

#[test]
fn large_rollout_reopens_appends_and_rebuilds_after_replacement() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let (sources, path, day) = setup(root)?;
    let mut f = fs::File::create(&path)?;
    writeln!(
        f,
        "{}",
        json!({"type":"session_meta","payload":{"cwd":root,"id":"12345678-9abc-1234-8abc-112233445566"}})
    )?;
    writeln!(
        f,
        "{}",
        json!({"type":"turn_context","payload":{"model":"demo"}})
    )?;
    writeln!(f, "{}", event(BEFORE, 100, 60, 10))?;
    let padding = json!({"type":"response_item","payload":{"text":"a".repeat(1000)}}).to_string();
    let block = format!("{padding}\n").repeat(1024);
    for _ in 0..129 {
        f.write_all(block.as_bytes())?;
    }
    writeln!(f, "{}", event(TODAY, 150, 90, 30))?;
    writeln!(
        f,
        "{}",
        json!({"type":"token_usage_record","payload":{"usage":{"input_tokens":150}}})
    )?;
    drop(f);
    let cached = cache::Cache::open(root)?;
    let first = daily(&sources, &day, Some(&cached)).unwrap();
    assert_eq!(first.rows["demo"], [20, 20, 30, 0]);
    assert_eq!(first.by_tool, [70, 0]);
    assert_eq!(first.projects[root].rows["demo"], [20, 20, 30, 0]);
    assert!(!first.partial);
    drop(cached);
    let db = root.join("history-cache/usage-v1.sqlite");
    let contents = fs::read(&db)?;
    assert!(contents.len() < 128 * 1024);
    assert!(!contents.windows(12).any(|s| s == b"rollout-test"));
    let cache = cache::Cache::open(root)?;
    // 用回调调用次数区分命中和冷扫：完整扫描需要 13 万次以上。
    let check = |expected| {
        let (files, _) = reader::price_files(&sources, &|| true);
        let calls = std::cell::Cell::new(0);
        let r = scan_period(
            files.iter().map(|(t, f)| (*t, f, None)),
            &|| {
                calls.set(calls.get() + 1);
                calls.get() < 200
            },
            &day,
            true,
            Some(&cache),
        );
        assert_eq!(r.by_tool, [expected, 0]);
        assert!(!r.partial);
    };
    check(70);
    let mut f = fs::OpenOptions::new().append(true).open(&path)?;
    writeln!(f, "{}", event(TODAY, 150, 90, 30))?;
    writeln!(f, "{}", event(TODAY, 220, 100, 40))?;
    drop(f);
    check(150);
    let (files, _) = reader::price_files(&sources, &|| true);
    let r = scan_period(
        files.iter().map(|(t, f)| (*t, f, None)),
        &|| true,
        &day,
        false,
        Some(&cache),
    );
    assert_eq!(r.rows["demo"], [120, 40, 100, 0]);
    fs::write(&path, format!("{}\n", event(TODAY, 2, 0, 4)))?;
    assert_eq!(daily(&sources, &day, Some(&cache)).unwrap().by_tool, [6, 0]);
    fs::write(
        &path,
        format!("{}\n{}\n", event(TODAY, 9, 3, 5), event(TODAY, 10, 3, 7)),
    )?;
    assert_eq!(
        daily(&sources, &day, Some(&cache)).unwrap().by_tool,
        [17, 0]
    );
    Ok(())
}

#[test]
fn daily_revalidates_cross_day_incomplete_tail_and_corrupt_cache() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let (sources, path, day) = setup(root)?;
    let next = day.end.."2025-01-04T00:00:00Z".parse()?;
    fs::write(
        &path,
        format!(
            "{}\n{}\n",
            event(BEFORE, 40, 10, 0),
            event(TODAY, 60, 10, 2)
        ),
    )?;
    let db = cache::Cache::open(root)?;
    assert_eq!(daily(&sources, &day, Some(&db)).unwrap().by_tool, [22, 0]);
    let mut f = fs::OpenOptions::new().append(true).open(&path)?;
    let new = event("2025-01-03T00:00:00Z", 90, 30, 7);
    write!(f, "{}", &new[..30])?;
    assert!(daily(&sources, &next, Some(&db)).is_none());
    writeln!(f, "{}", &new[30..])?;
    drop(f);
    assert_eq!(daily(&sources, &next, Some(&db)).unwrap().by_tool, [35, 0]);
    drop(db);
    fs::write(
        root.join("history-cache/usage-v1.sqlite"),
        b"invalid database",
    )?;
    assert!(cache::Cache::open(root).is_err());
    assert_eq!(daily(&sources, &next, None).unwrap().by_tool, [35, 0]);
    Ok(())
}

#[test]
fn linked_rollout_streams_past_old_limits_and_rejects_mixed_sessions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("log.jsonl");
    let mut writer = fs::File::create(&path)?;
    writeln!(writer, "{}", event(BEFORE, 100, 5, 3))?;
    writeln!(writer, "{{\"type\":\"response_item\",\"data\":\"")?;
    writer.set_len(26 * 1024 * 1024)?;
    drop(writer);
    let mut writer = fs::OpenOptions::new().append(true).open(&path)?;
    writeln!(writer, "\n{}", event(TODAY, 110, 9, 5))?;
    let mut file = fs::File::open(&path)?;
    let snap = linked_sample(Tool::Codex, "parent", &mut file, None, &|| true)?.unwrap();
    assert_eq!(snap.report().totals(), [101, 5, 9, 0]);
    writeln!(writer, "{{\"type\":\"session_meta\"}}")?;
    assert!(linked_sample(Tool::Codex, "parent", &mut file, Some(&snap), &|| true).is_err());
    Ok(())
}

#[test]
fn codex_completed_messages_count_once_across_samples_and_legacy_mirrors() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("log.jsonl");
    let event = |payload: &str| {
        format!(r#"{{"timestamp":"{TODAY}","ordinal":1,"type":"event_msg","payload":{payload}}}"#)
    };
    let user = event(r#"{"type":"item_completed","item":{"type":"UserMessage","id":"u1"}}"#);
    let reply = event(r#"{"type":"item_completed","item":{"type":"AgentMessage","id":"a1"}}"#);
    let start = event(r#"{"type":"task_started"}"#);
    let mut writer = fs::File::create(&path)?;
    writeln!(writer, "{start}\n{user}\n{reply}")?;
    let mut file = fs::File::open(&path)?;
    let first = linked_sample(Tool::Codex, "parent", &mut file, None, &|| true)?.unwrap();
    assert_eq!(first.report().activity, [1, 1, 0]);

    let legacy = event(r#"{"type":"agent_message"}"#);
    writeln!(writer, "{reply}\n{legacy}\n{start}\n{legacy}")?;
    let next = linked_sample(Tool::Codex, "parent", &mut file, Some(&first), &|| true)?.unwrap();
    assert_eq!(next.report().activity, [1, 2, 0]);
    assert!(next.report().tools.is_empty());
    Ok(())
}

#[test]
fn linked_rollout_counts_nested_tools_once_across_appended_samples() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("log.jsonl");
    let line = |kind: &str, payload: serde_json::Value| {
        // 与 rollout 的字段顺序一致，跳过规则按行首匹配。
        format!("{{\"timestamp\":\"{TODAY}\",\"type\":\"{kind}\",\"payload\":{payload}}}\n")
    };
    let item = |id: &str, output: &str| {
        // `type` 在前，不经 json! 重排。
        let item = json!({"type":"McpToolCall","id":id,"server":"dbx","tool":"dbx_query",
            "result":output});
        format!(
            "{{\"timestamp\":\"{TODAY}\",\"type\":\"event_msg\",\
             \"payload\":{{\"type\":\"item_completed\",\"item\":{item}}}}}\n"
        )
    };
    let direct = json!({"type":"function_call","name":"impact","namespace":"mcp__gitnexus",
        "call_id":"c1","arguments":"{}"});
    fs::write(
        &path,
        line("response_item", direct) + &item("exec-1", "") + &event(TODAY, 100, 5, 3) + "\n",
    )?;
    let mut file = fs::File::open(&path)?;
    let first = linked_sample(Tool::Codex, "parent", &mut file, None, &|| true)?.unwrap();
    assert_eq!(first.report().activity, [0, 0, 2]);

    // 第一次采样之后才写入完成事件，另有一条超过单行上限的工具结果。
    let end = json!({"type":"mcp_tool_call_end","call_id":"c1",
        "invocation":{"server":"gitnexus","tool":"impact"}});
    let mut writer = fs::OpenOptions::new().append(true).open(&path)?;
    write!(
        writer,
        "{}{}{}",
        line("event_msg", end),
        item("exec-2", ""),
        item("exec-3", &"x".repeat(2 * 1024 * 1024))
    )?;
    let next = linked_sample(Tool::Codex, "parent", &mut file, Some(&first), &|| true)?.unwrap();
    let report = next.report();
    assert_eq!(report.activity, [0, 0, 3]);
    assert_eq!(report.tools.mcp["gitnexus"]["impact"], 1);
    assert_eq!(report.tools.mcp["dbx"]["dbx_query"], 2);
    assert_eq!(report.totals(), [95, 3, 5, 0]);
    assert!(!report.partial);
    Ok(())
}

#[test]
#[ignore = "local read-only verification on an explicitly selected Codex sessions directory"]
fn local_daily_rollout_probe() -> anyhow::Result<()> {
    let mut sources = reader::Sources::default();
    sources.set(
        Tool::Codex,
        Some(std::env::var("CLI_MANAGER_TEST_CODEX_SESSIONS")?.into()),
    );
    let dir = tempfile::tempdir()?;
    let day = local_day(&jiff::Zoned::now()).unwrap();
    for _ in 0..2 {
        let start = std::time::Instant::now();
        let db = cache::Cache::open(dir.path())?;
        let report = daily(&sources, &day, Some(&db)).unwrap();
        println!(
            "sessions={} skipped={} partial={} tokens={} db_bytes={} ms={}",
            report.counted,
            report.skipped,
            report.partial,
            report.by_tool[0],
            fs::metadata(dir.path().join("history-cache/usage-v1.sqlite"))?.len(),
            start.elapsed().as_millis()
        );
        assert!(report.by_tool[0] > 0);
        assert_eq!(report.skipped, 0);
    }
    Ok(())
}
