use super::*;
use serde_json::Value;

fn valid_id(id: &str) -> bool {
    id.strip_prefix("ses_").is_some_and(|s| {
        !s.is_empty() && s.len() <= 256 && s.bytes().all(|c| c.is_ascii_alphanumeric())
    })
}

pub(super) fn catalog(file: Candidate, current: &impl Fn() -> bool) -> io::Result<Vec<Entry>> {
    let db = sqlite::open(&file)?;
    let mut rows = Vec::new();
    let sql = c"SELECT s.id,s.directory,s.title,s.time_updated,
                    (SELECT count(*) FROM message m WHERE m.session_id=s.id)
              FROM session s ORDER BY s.time_updated DESC LIMIT 8193";
    db.query(sql, None, current, |row| {
        let id = row.text(0);
        if !valid_id(&id) {
            return Ok(true);
        }
        let data = Conversation {
            id,
            cwd: row.text(1),
            title: row.text(2),
            ..Default::default()
        };
        let updated = row.text(3).parse().ok().and_then(formats::epoch);
        let count = row.text(4).parse().unwrap_or_default();
        if let Some(entry) = data.entry(
            Kind::OpenCode,
            &file.path,
            file.clone(),
            updated,
            Some(count),
        ) {
            rows.push(entry);
        }
        Ok(true)
    })?;
    file.open()?;
    Ok(rows)
}

pub(super) fn read(item: &Entry, current: &impl Fn() -> bool) -> io::Result<Conversation> {
    let id = item
        .native_id
        .as_deref()
        .filter(|s| valid_id(s))
        .ok_or(io::ErrorKind::InvalidData)?;
    let db = sqlite::open(&item.file)?;
    let mut data = Conversation::default();
    let mut last = String::new();
    let mut count = 0;
    let sql = c"SELECT m.id,m.data,m.time_created,p.data
              FROM message m JOIN part p ON p.message_id=m.id AND p.session_id=m.session_id
              WHERE m.session_id=?1 ORDER BY m.time_created,m.id,p.time_created,p.id LIMIT 120001";
    db.query(sql, Some(id), current, |row| {
        count += 1;
        if count > 120_000 {
            data.partial = true;
            return Ok(false);
        }
        let mid = row.text(0);
        let Ok(msg) = serde_json::from_str::<Value>(&row.text(1)) else {
            data.partial = true;
            return Ok(true);
        };
        let Ok(part) = serde_json::from_str::<Value>(&row.text(3)) else {
            data.partial = true;
            return Ok(true);
        };
        let time = row.text(2).parse().ok().and_then(formats::epoch);
        match formats::string(&part, &["type"]) {
            "text" if part["synthetic"] != true => {
                let role = match formats::string(&msg, &["role"]) {
                    "user" => Role::User,
                    "assistant" => Role::Assistant,
                    _ => return Ok(true),
                };
                let text = formats::string(&part, &["text"]);
                if mid == last
                    && let Some(prev) = data.messages.last_mut()
                    && prev.role == role
                {
                    if data.bytes + text.len() > MAX_BYTES {
                        data.partial = true;
                        return Ok(false);
                    }
                    prev.text.push_str(text);
                    data.bytes += text.len();
                } else {
                    data.push(role, time, "", text.to_owned());
                }
                last = mid;
            }
            "tool" => {
                let state = &part["state"];
                let name = formats::string(&part, &["tool", "name"]);
                let input = state.get("input").unwrap_or(&part["input"]);
                data.push(Role::Call, time, name, formats::display(input));
                data.push(Role::Result, time, name, formats::display(&state["output"]));
                data.push(Role::Error, time, name, formats::display(&state["error"]));
            }
            _ => {}
        }
        Ok(!data.full)
    })?;
    item.file.open()?;
    Ok(data)
}

pub(super) fn read_usage(
    file: &Candidate,
    current: &impl Fn() -> bool,
) -> io::Result<Vec<RawUsageEvent>> {
    let db = sqlite::open(file)?;
    let mut events = Vec::new();
    let sql =
        c"SELECT session_id,time_created,data FROM message ORDER BY time_created DESC LIMIT 200000";
    db.query(sql, None, current, |row| {
        let session_id = row.text(0);
        if !valid_id(&session_id) {
            return Ok(true);
        }
        let Ok(msg) = serde_json::from_str::<Value>(&row.text(2)) else {
            return Ok(true);
        };
        if formats::string(&msg, &["role"]) != "assistant" {
            return Ok(true);
        }
        let tokens_val = &msg["tokens"];
        if tokens_val.is_null() {
            return Ok(true);
        }
        let input = tokens_val["input"].as_u64().unwrap_or(0);
        let output = tokens_val["output"].as_u64().unwrap_or(0);
        let cache_read = tokens_val["cache"]["read"].as_u64().unwrap_or(0);
        let cache_write = tokens_val["cache"]["write"].as_u64().unwrap_or(0);
        let counts = [input, output, cache_read, cache_write];
        if counts == [0; 4] || counts.iter().any(|&n| n > 1_000_000_000_000) {
            return Ok(true);
        }
        let raw_model = formats::string(&msg, &["modelID", "model_id", "model"]);
        let model = if crate::provider::model_name(raw_model) {
            raw_model.to_owned()
        } else {
            String::new()
        };
        let ts_ms = row
            .text(1)
            .parse::<i64>()
            .ok()
            .and_then(formats::epoch)
            .map(|t| t.as_millisecond())
            .unwrap_or(0);
        // 优先用流式结束时刻，它不含工具执行时间。
        let time = |key: &str| msg["time"][key].as_i64();
        let latency_ms = time("created")
            .filter(|&start| start > 0)
            .and_then(|start| {
                time("streamed")
                    .filter(|&end| end > start)
                    .or(time("completed"))?
                    .checked_sub(start)
            })
            .unwrap_or(0)
            .max(0);
        events.push(RawUsageEvent {
            session_id,
            timestamp_ms: ts_ms,
            model,
            tokens: counts,
            latency_ms,
        });
        Ok(true)
    })?;
    file.open()?;
    Ok(events)
}

#[test]
fn sqlite_reads_two_sessions_without_cross_contamination() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("中文 历史/opencode.db");
    fs::create_dir(path.parent().unwrap()).unwrap();
    crate::sqlite::execute_batch_for_test(
        &path,
        "CREATE TABLE session(id,directory,title,time_updated);
         CREATE TABLE message(id,session_id,time_created,data);
         CREATE TABLE part(id,session_id,message_id,time_created,data);
         INSERT INTO session VALUES ('ses_A','demo','a',100),('ses_B','demo','b',101);
         INSERT INTO message VALUES ('m1','ses_A',100,'{\"role\":\"user\"}'),('m2','ses_B',101,'{\"role\":\"assistant\"}');
         INSERT INTO part VALUES ('p1','ses_A','m1',100,'{\"type\":\"text\",\"text\":\"alpha\"}'),('p2','ses_B','m2',101,'{\"type\":\"text\",\"text\":\"beta\"}');",
    )
    .unwrap();
    let before = fs::read(&path).unwrap();
    let (rows, stats) = super::scan(Kind::OpenCode, &path, vec![], ScanMode::Fast, &|| true);
    assert_eq!(stats.shown, 2);
    assert_ne!(rows[0].id, rows[1].id);
    assert_eq!(
        super::read(&rows[0], &|| true).unwrap().messages[0].text,
        "beta"
    );
    assert_eq!(
        super::read(&rows[1], &|| true).unwrap().messages[0].text,
        "alpha"
    );
    assert!(
        super::search(&rows[0], "alpha", &|| true)
            .unwrap()
            .is_none()
    );
    assert!(super::read(&rows[1], &|| false).is_err());
    assert!(!rows[0].can_resume());
    assert_eq!(before, fs::read(&path).unwrap());
    #[cfg(target_os = "macos")]
    {
        std::os::unix::fs::symlink(&path, path.with_file_name("opencode.db-wal")).unwrap();
        assert!(super::read(&rows[0], &|| true).is_err());
        assert!(
            super::scan(Kind::OpenCode, &path, vec![], ScanMode::Fast, &|| true)
                .1
                .unavailable
        );
    }
}

#[test]
fn usage_latency_prefers_streamed_time_over_tool_wait() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("opencode.db");
    let message = |id: &str, time: &str| {
        format!(
            r#"INSERT INTO message VALUES ('{id}','ses_A',{id},'{{"role":"assistant","modelID":"m","tokens":{{"input":1,"output":300}},"time":{time}}}');"#
        )
    };
    crate::sqlite::execute_batch_for_test(
        &path,
        &[
            "CREATE TABLE session(id,directory,title,time_updated);
             CREATE TABLE message(id,session_id,time_created,data);
             CREATE TABLE part(id,session_id,message_id,time_created,data);
             INSERT INTO session VALUES ('ses_A','demo','a',100);"
                .to_owned(),
            message("1", r#"{"created":1000,"streamed":5000,"completed":60000}"#),
            message("2", r#"{"created":1000,"streamed":900,"completed":8000}"#),
            message("3", r#"{"created":1000}"#),
        ]
        .concat(),
    )
    .unwrap();
    let (rows, _) = super::scan(Kind::OpenCode, &path, vec![], &|| true);
    let latency: Vec<_> = read_usage(&rows[0].file, &|| true)
        .unwrap()
        .iter()
        .map(|event| event.latency_ms)
        .collect();
    assert_eq!(latency, [0, 7_000, 4_000]);
}
