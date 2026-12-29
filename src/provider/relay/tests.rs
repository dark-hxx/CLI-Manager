#![cfg(windows)]
use super::*;
use crate::provider::{LaunchProvider, Managed};
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

fn setup(tool: Tool, mode: Mode, addresses: &[String]) -> Settings {
    let mut prefs = Settings::default();
    let mut ids = vec![];
    for (i, address) in addresses.iter().enumerate() {
        let mut m = Managed::new(tool);
        m.base_url = format!("http://{address}");
        m.model = format!("model-{i}");
        assert!(m.import_key(tool, "Test", &format!("fixture-key-{i}"), true, true));
        let id = prefs.allocate();
        ids.push(id);
        prefs.providers.push(Provider {
            id,
            name: format!("sample-{i}"),
            tool,
            target: String::new(),
            managed: Some(m),
        });
    }
    assert!(prefs.set_relay(
        tool,
        Queue {
            ids,
            mode,
            failures: 1,
            ..Queue::default()
        }
    ));
    prefs
}

fn fixture() -> (TcpListener, String) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    l.set_nonblocking(true).unwrap();
    (l, addr)
}

fn respond(listener: TcpListener, replies: Vec<&'static str>) -> thread::JoinHandle<Vec<String>> {
    thread::spawn(move || {
        let mut requests = Vec::new();
        for reply in replies {
            let start = Instant::now();
            let mut stream = loop {
                if let Ok((s, _)) = listener.accept() {
                    break s;
                }
                assert!(start.elapsed() < Duration::from_secs(8), "missing request");
                thread::sleep(Duration::from_millis(10));
            };
            // Windows 上 accept 的流会继承监听器的非阻塞标志。
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut data = vec![];
            loop {
                let mut chunk = [0; 2048];
                let count = stream.read(&mut chunk).unwrap();
                assert!(count > 0);
                data.extend_from_slice(&chunk[..count]);
                if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let len = String::from_utf8_lossy(&data[..end])
                        .to_ascii_lowercase()
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: ")?.parse::<usize>().ok())
                        .unwrap_or(0);
                    if data.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            requests.push(String::from_utf8(data).unwrap());
            stream.write_all(reply.as_bytes()).unwrap();
        }
        requests
    })
}

fn send(lease: &Lease, path: &str, key: &str) -> String {
    let host = lease.base.strip_prefix("http://").unwrap();
    let mut s = TcpStream::connect(host).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let body = r#"{"model":"model-0","probe":1}"#;
    write!(s,"POST {path} HTTP/1.1\r\nHost: {host}\r\nAuthorization: Bearer {key}\r\nCookie: private\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",body.len()).unwrap();
    let mut reply = String::new();
    s.read_to_string(&mut reply).unwrap();
    reply
}

const BUSY: &str = "HTTP/1.1 429 Busy\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

#[test]
#[ignore = "requires installed Claude Code; isolated Home, synthetic loopback only"]
fn real_claude_print_reaches_backup_with_its_own_key() -> Result<()> {
    use crate::{
        model::Language,
        terminal::{Runtime, Session},
    };
    let dir = tempfile::tempdir_in(std::env::current_dir()?.join("target"))?;
    let cwd = dir.path().join("project");
    std::fs::create_dir(dir.path().join(".claude"))?;
    std::fs::create_dir(&cwd)?;
    let (a, addr_a) = fixture();
    let (b, addr_b) = fixture();
    let mut prefs = setup(Tool::Claude, Mode::Auto, &[addr_a, addr_b]);
    prefs.providers[0].managed.as_mut().unwrap().model = "claude-sonnet-4-6".into();
    let one = respond(a, vec![BUSY]);
    let two = respond(
        b,
        vec![concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_fixture\",\"type\":\"message\",\"role\":\"assistant\",\"model\":\"claude-sonnet-4-6\",\"content\":[],\"usage\":{\"input_tokens\":1,\"output_tokens\":0}}}\n\n",
            "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"claude_backup_confirmed\"}}\n\n",
            "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
            "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
            "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n"
        )],
    );
    let runtime = Runtime {
        home: Some(dir.path().into()),
        lang: Language::English,
        wsl: false,
        cmd_init: false,
        agent_key: None,
        custom_shell: None,
        connections: Default::default(),
        history: 1000,
        status: None,
    };
    let launch = LaunchProvider::capture(&prefs.providers[0], &prefs);
    let (session, _) = Session::spawn_project(
        &cwd,
        Tool::Claude,
        Some(launch),
        "--bare -p relay_fixture",
        "",
        runtime,
    )?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !session.done()
        && !session.text().contains("claude_backup_confirmed")
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(80));
    }
    assert!(
        session.text().contains("claude_backup_confirmed"),
        "{}",
        session.text().chars().take(500).collect::<String>()
    );
    assert!(one.join().unwrap()[0].contains("x-api-key: fixture-key-0"));
    assert!(two.join().unwrap()[0].contains("x-api-key: fixture-key-1"));
    Ok(())
}

#[test]
#[ignore = "requires installed Codex and ConPTY; isolated Home, synthetic loopback only"]
fn real_codex_exec_uses_relay_and_receives_backup_stream() -> Result<()> {
    use crate::{
        model::Language,
        terminal::{Runtime, Session},
    };
    let dir = tempfile::tempdir_in(std::env::current_dir()?.join("target"))?;
    let home = dir.path().join(".codex");
    let cwd = dir.path().join("project");
    std::fs::create_dir(&home)?;
    std::fs::create_dir(&cwd)?;
    std::fs::write(
        home.join("config.toml"),
        "check_for_update_on_startup=false\n[analytics]\nenabled=false\n",
    )?;
    let (a, addr_a) = fixture();
    let (b, addr_b) = fixture();
    let mut prefs = setup(Tool::Codex, Mode::Auto, &[addr_a, addr_b]);
    prefs.providers[0].managed.as_mut().unwrap().model = "gpt-5.4".into();
    let one = respond(a, vec![BUSY]);
    let two = respond(
        b,
        vec![concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_fixture\"}}\n\n",
            "data: {\"type\":\"response.output_item.done\",\"item\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"backup_fixture_confirmed\"}]}}\n\n",
            "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_fixture\",\"status\":\"completed\"}}\n\n"
        )],
    );
    let runtime = Runtime {
        home: Some(dir.path().into()),
        lang: Language::English,
        wsl: false,
        cmd_init: false,
        agent_key: None,
        custom_shell: None,
        connections: Default::default(),
        history: 1000,
        status: None,
    };
    let launch = LaunchProvider::capture(&prefs.providers[0], &prefs);
    let (session, _) = Session::spawn_project(
        &cwd,
        Tool::Codex,
        Some(launch),
        "exec --skip-git-repo-check --ephemeral relay_fixture",
        "",
        runtime,
    )?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !session.done()
        && !session.text().contains("backup_fixture_confirmed")
        && Instant::now() < deadline
    {
        thread::sleep(Duration::from_millis(80));
    }
    let output = session.text();
    assert!(
        output.contains("backup_fixture_confirmed"),
        "{}",
        output.chars().take(500).collect::<String>()
    );
    assert!(one.join().unwrap()[0].contains("Bearer fixture-key-0"));
    assert!(two.join().unwrap()[0].contains("Bearer fixture-key-1"));
    Ok(())
}
const OK: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\nSet-Cookie: secret\r\n\r\ndata: event\n\n";

#[test]
fn native_launch_streams_to_fallback_and_opens_circuit_without_forwarding_local_token() -> Result<()>
{
    for tool in [Tool::Codex, Tool::Claude] {
        let (first, a) = fixture();
        let (second, b) = fixture();
        let prefs = setup(tool, Mode::Auto, &[a, b]);
        let restored = Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
        let mut plan = LaunchProvider::capture(&restored.providers[0], &restored);
        if tool == Tool::Codex {
            plan.resume_codex("historical".into())?;
        }
        let (mut args, mut env) = (vec![], HashMap::new());
        let (mut prepared, lease) =
            plan.prepare_for_pty(tool, &mut args, &mut env, true, &restored.connections)?;
        let lease = lease.unwrap();
        assert!(env.values().any(|v| v == lease.token.as_str()));
        assert!(!env.values().any(|v| v.contains("fixture-key-")));
        assert!(!args.iter().any(|v| v.contains(lease.token.as_str())));
        let root = tempfile::tempdir()?;
        let path = if tool == Tool::Codex {
            std::fs::create_dir(root.path().join(".codex"))?;
            prepared.materialize(Some(root.path()), root.path(), prefs.lang)?;
            let profile = std::fs::read_to_string(
                root.path()
                    .join(".codex")
                    .join(format!("{}.config.toml", prepared.target.unwrap())),
            )?;
            assert!(!profile.contains(&lease.base) && !profile.contains(lease.token.as_str()));
            assert!(
                args.iter()
                    .any(|v| v.contains("model_providers.historical.base_url")
                        && v.contains(&lease.base))
            );
            "/v1/responses"
        } else {
            let raw = std::fs::read_to_string(prepared.target.unwrap())?;
            assert!(raw.contains(&lease.base) && !raw.contains(lease.token.as_str()));
            "/v1/messages?beta=true"
        };
        assert!(send(&lease, path, "incorrect").starts_with("HTTP/1.1 401"));
        assert!(send(&lease, "/other", &lease.token).starts_with("HTTP/1.1 404"));
        let one = respond(first, vec![BUSY]);
        let two = respond(second, vec![OK, OK]);
        for _ in 0..2 {
            let reply = send(&lease, path, &lease.token);
            assert!(
                reply.starts_with("HTTP/1.1 200")
                    && reply.contains("data: event")
                    && !reply.contains("secret"),
                "{reply}"
            );
        }
        assert!(one.join().unwrap()[0].contains("fixture-key-0"));
        for forwarded in two.join().unwrap() {
            assert!(forwarded.contains("fixture-key-1") && forwarded.contains("model-1"));
            assert!(
                !forwarded.contains("private")
                    && !forwarded.contains("fixture-key-0")
                    && !forwarded.contains(lease.token.as_str())
            );
        }
        assert!(live(tool).iter().any(|s| s.attempts == 3
            && s.failures == 1
            && s.current == Some(prefs.providers[1].id)
            && s.cooling == [s.primary]));
        let addr = lease.base.trim_start_matches("http://").to_owned();
        drop(lease);
        let start = Instant::now();
        while TcpStream::connect(&addr).is_ok() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok(())
}

#[test]
fn manual_relay_returns_429_and_auto_never_replays_client_errors_or_redirects() -> Result<()> {
    let tool = Tool::Codex;
    for (mode, response, code) in [
        (Mode::Manual, BUSY, 429),
        (
            Mode::Auto,
            "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n",
            400,
        ),
        (
            Mode::Auto,
            "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1\r\nContent-Length: 0\r\n\r\n",
            502,
        ),
    ] {
        let (first, a) = fixture();
        let (second, b) = fixture();
        let prefs = setup(tool, mode, &[a, b]);
        let lease = Snapshot::capture(&prefs.providers[0], &prefs)
            .unwrap()
            .start(tool, "", prefs.lang, &HashMap::new())?;
        let one = respond(first, vec![response]);
        assert!(
            send(&lease, "/v1/responses", &lease.token).starts_with(&format!("HTTP/1.1 {code}"))
        );
        one.join().unwrap();
        assert!(second.accept().is_err());
    }
    Ok(())
}

#[test]
fn retries_stop_at_configured_limit_and_skip_open_circuits() -> Result<()> {
    let (first, a) = fixture();
    let (second, b) = fixture();
    let (third, c) = fixture();
    let mut prefs = setup(Tool::Codex, Mode::Auto, &[a, b, c]);
    let mut queue = prefs.relay(Tool::Codex).clone();
    queue.retries = 1;
    assert!(prefs.set_relay(Tool::Codex, queue));
    let lease = Snapshot::capture(&prefs.providers[0], &prefs)
        .unwrap()
        .start(Tool::Codex, "", prefs.lang, &HashMap::new())?;
    let one = respond(first, vec![BUSY]);
    let two = respond(
        second,
        vec!["HTTP/1.1 503 Unavailable\r\nContent-Length: 0\r\n\r\n"],
    );
    assert!(send(&lease, "/v1/responses", &lease.token).starts_with("HTTP/1.1 503"));
    one.join().unwrap();
    two.join().unwrap();
    assert!(third.accept().is_err());
    let three = respond(third, vec![OK]);
    assert!(send(&lease, "/v1/responses", &lease.token).contains("data: event"));
    assert!(three.join().unwrap()[0].contains("fixture-key-2"));
    Ok(())
}

#[test]
fn interrupted_stream_never_replays_but_cools_down_for_next_request() -> Result<()> {
    let (first, a) = fixture();
    let (second, b) = fixture();
    let prefs = setup(Tool::Codex, Mode::Auto, &[a, b]);
    let lease = Snapshot::capture(&prefs.providers[0], &prefs)
        .unwrap()
        .start(Tool::Codex, "", prefs.lang, &HashMap::new())?;
    let server = thread::spawn(move || -> Result<()> {
        first.set_nonblocking(false)?;
        let (mut socket, _) = first.accept()?;
        socket.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut buf = [0; 1024];
        let _ = socket.read(&mut buf)?;
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: 8192\r\n\r\ndata: partial\n\n")?;
        thread::sleep(Duration::from_millis(150));
        Ok(())
    });
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let res = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()?
            .post(format!("{}/v1/responses", lease.base))
            .bearer_auth(lease.token.as_str())
            .body(r#"{"model":"model-0"}"#)
            .send()
            .await?;
        assert!(res.status().is_success());
        assert!(res.bytes().await.is_err());
        Ok::<_, anyhow::Error>(())
    })?;
    server.join().unwrap()?;
    assert!(second.accept().is_err());
    let two = respond(second, vec![OK]);
    assert!(send(&lease, "/v1/responses", &lease.token).contains("data: event"));
    assert!(two.join().unwrap()[0].contains("fixture-key-1"));
    Ok(())
}

#[test]
fn queue_protects_members_and_rechecks_consent_but_other_routes_stay_direct() -> Result<()> {
    let tool = Tool::Claude;
    let mut prefs = setup(
        tool,
        Mode::Auto,
        &["127.0.0.1:1".into(), "127.0.0.1:2".into()],
    );
    let [a, b] = [prefs.providers[0].id, prefs.providers[1].id];
    assert!(!prefs.remove_provider(b) && !prefs.set_provider_enabled(a, false));
    let mut invalid = prefs.relay(tool).clone();
    invalid.ids.push(b);
    assert!(!prefs.set_relay(tool, invalid));
    assert!(!prefs.set_relay(Tool::Codex, prefs.relay(tool).clone()));
    assert!(Snapshot::capture(&prefs.providers[1], &prefs).is_none());
    let plan = LaunchProvider::capture(&prefs.providers[0], &prefs);
    let mut env = HashMap::new();
    assert!(
        plan.prepare_for_pty(tool, &mut vec![], &mut env, false, &prefs.connections)?
            .1
            .is_none()
    );
    assert_eq!(env["ANTHROPIC_API_KEY"], "fixture-key-0");
    prefs.providers[1].managed.as_mut().unwrap().base_url = "http://127.0.0.1:3".into();
    let snap = Snapshot::capture(&prefs.providers[0], &prefs).unwrap();
    assert!(snap.start(tool, "", prefs.lang, &HashMap::new()).is_err());
    assert!(prefs.set_relay(tool, Queue::default()));
    assert!(Snapshot::capture(&prefs.providers[0], &prefs).is_none());
    assert!(prefs.remove_provider(b));
    Ok(())
}
