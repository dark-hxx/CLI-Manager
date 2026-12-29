use super::*;
use serde_json::json;

#[test]
fn auto_title_excludes_older_sessions_context_tools_and_changed_files() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let mut prefs = Settings::default();
    assert_eq!(prefs.history_naming, Config::default());
    prefs
        .session_sources
        .set(Tool::Codex, Some(temp.path().into()));
    let path = temp.path().join("rollout-demo.jsonl");
    let records = [
        json!({"timestamp":"2026-02-01T00:00:00Z","type":"session_meta","payload":{"instructions":"hidden"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"# AGENTS.md instructions for C:"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"<skills_instructions>hidden"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","output":"hidden"}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_image","data":"hidden"},{"type":"input_text","text":"修复按钮"}]}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"other"}}),
    ];
    std::fs::write(&path, records.map(|item| item.to_string()).join("\n"))?;
    let entries =
        crate::session_history::reader::scan(&prefs.session_sources, None, || true).entries;
    let entry = &entries[0];
    let ts = "2026-02-01T00:00:00Z"
        .parse::<jiff::Timestamp>()?
        .as_millisecond();
    assert_eq!(
        input(entry, Some(ts - 1), &|| true).as_deref(),
        Some("修复按钮")
    );
    assert_eq!(input(entry, Some(ts + 1), &|| true), None);
    assert_eq!(input(entry, None, &|| false), None);
    std::fs::write(&path, b"changed")?;
    assert_eq!(input(entry, None, &|| true), None);
    Ok(())
}

#[test]
fn antigravity_title_uses_its_first_user_message() -> anyhow::Result<()> {
    use crate::session_history::adapters::{Kind, scan};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let id = "018f0012-aaaa-4000-8181-0123456789ab";
    let path = root.join(format!(
        "brain/{id}/.system_generated/logs/transcript.jsonl"
    ));
    std::fs::create_dir_all(path.parent().unwrap())?;
    std::fs::write(
        &path,
        concat!(
            r#"{"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>描述第一个任务</USER_REQUEST>"}"#,
            "\n",
            r#"{"type":"PLANNER_RESPONSE","source":"MODEL","status":"DONE","content":"assistant"}"#,
            "\n",
            r#"{"type":"USER_INPUT","status":"DONE","content":"<USER_REQUEST>second</USER_REQUEST>"}"#
        ),
    )?;
    let (entries, _) = scan(Kind::Antigravity, root, vec![], &|| true);
    let entry = entries.into_iter().next().unwrap();
    assert_eq!(
        input(&entry, None, &|| true).as_deref(),
        Some("描述第一个任务")
    );
    assert_eq!(input(&entry, None, &|| false), None);
    Ok(())
}

#[test]
fn generated_title_filters_non_text_and_limits_output() {
    let parse = |value| request::response(&value, "dummy-token");
    assert_eq!(
        parse(json!({"content":[{"type":"text","text":" **新标题** "}]})).as_deref(),
        Some("新标题")
    );
    assert_eq!(parse(json!({"output_text":"dummy-token"})), None);
    assert_eq!(
        parse(json!({"output_text":"unsafe","output":[{"type":"function_call"}]})),
        None
    );
    assert_eq!(parse(json!({"content":[{"type":"tool_use"}]})), None);
    assert_eq!(
        parse(json!({"output_text":"词".repeat(100)}))
            .unwrap()
            .len(),
        255
    );
    assert_eq!(
        parse(json!({"output_text":"a ".repeat(100)}))
            .unwrap()
            .split_whitespace()
            .count(),
        64
    );
    assert!(!valid_prompt("bad\0prompt"));
    assert!(!valid_prompt(&"测".repeat(1400)));
}

#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
#[test]
fn title_post_uses_bound_provider_and_only_selected_input() -> anyhow::Result<()> {
    const INPUT: &str = "question\n\"中文\" \\path\\\nurl = https://example.invalid/";
    use crate::provider::{Managed, ProviderKey};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
        thread,
        time::{Duration, Instant},
    };
    for tool in [Tool::Claude, Tool::Codex] {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let base = format!("http://{}", listener.local_addr()?);
        let mut managed = Managed::new(tool);
        managed.base_url = base.clone();
        managed
            .keys
            .push(ProviderKey::first(crate::provider::platform::protect(
                &format!("{}\n{base}\ndummy-token", tool.command()),
            )?));
        let p = Provider {
            id: 1,
            tool,
            name: "Local test".into(),
            managed: Some(managed),
            target: String::new(),
        };
        let config = Config {
            provider: Some(1),
            model: "tiny".into(),
            prompt: "prompt".into(),
            enabled_at: None,
        };
        listener.set_nonblocking(true)?;
        let server = thread::spawn(move || -> anyhow::Result<()> {
            let deadline = Instant::now() + Duration::from_secs(6);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => return Err(e.into()),
                }
            };
            stream.set_nonblocking(false)?;
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            stream.set_write_timeout(Some(Duration::from_secs(5)))?;
            let mut reader = BufReader::new(&stream);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                anyhow::ensure!(reader.read_line(&mut headers)? > 0 && headers.len() < 16384);
            }
            let headers = headers.to_lowercase();
            let length: usize = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .unwrap()
                .parse()?;
            anyhow::ensure!(length < 65536);
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body)?;
            let value: serde_json::Value = serde_json::from_slice(&body)?;
            assert_eq!(value["model"], "tiny");
            assert_eq!(value["stream"], false);
            let result=if tool==Tool::Codex {
                assert!(headers.starts_with("post /v1/responses "));
                assert!(headers.contains("authorization: bearer dummy-token"));
                assert_eq!(value["input"],INPUT);
                assert_eq!(value["instructions"],"prompt");
                assert_eq!(value["store"],false);
                json!({"output":[{"type":"message","role":"assistant","content":[{"type":"output_text","text":"完成"}]}]})
            } else {
                assert!(headers.starts_with("post /v1/messages "));
                assert!(headers.contains("x-api-key: dummy-token"));
                assert_eq!(value["system"],"prompt");
                assert_eq!(value["messages"],json!([{"role":"user","content":INPUT}]));
                json!({"content":[{"type":"text","text":"完成"}]})
            }.to_string();
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{result}",
                result.len()
            )?;
            Ok(())
        });
        let answer = request::send(&p, &config, INPUT, &|| true);
        server.join().unwrap()?;
        assert_eq!(answer.as_deref(), Some("完成"));
    }
    Ok(())
}
