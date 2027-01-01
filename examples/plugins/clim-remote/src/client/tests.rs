use super::*;
use crate::agent::{AgentState, serve_on_listener};
use tokio::net::TcpListener;

/// 重试等待期间取消再连，旧的重连循环必须退出，否则每轮都会连两次。
#[tokio::test]
async fn cancelling_a_retry_and_reconnecting_keeps_one_loop() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?.to_string();
    let attempts = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = attempts.clone();
    tokio::spawn(async move {
        // 接上就断，让每次连接都失败。
        while listener.accept().await.is_ok() {
            seen.fetch_add(1, Ordering::SeqCst);
        }
    });
    let engine = ClientEngine::load(dir.path())?;
    engine.state.lock().unwrap().hosts.insert(
        "h".into(),
        HostRuntime::new(SavedHost {
            host_id: "h".into(),
            label: "h".into(),
            addr,
            host_pk_hex: hex_encode_32(&IdentityKey::generate().public_key),
            fingerprint_short: String::new(),
            read_only: false,
            last_connected_ms: 0,
            alias: None,
            os: RemoteOs::Other,
            distro: None,
        }),
    );
    engine.connect_host("h");
    tokio::time::timeout(Duration::from_secs(10), async {
        while engine.saved_hosts()[0].error.is_none() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await?;
    engine.disconnect_host("h");
    engine.connect_host("h");
    // 失败后依次等 1、2 秒：只剩一个循环时，两秒内最多 1 + 2 次。
    tokio::time::sleep(Duration::from_secs(2)).await;
    let n = attempts.load(Ordering::SeqCst);
    assert!((2..=3).contains(&n), "{n} attempts");
    engine.disconnect_host("h");
    tokio::task::spawn_blocking(move || drop(engine)).await?;
    Ok(())
}

#[tokio::test]
async fn client_engine_pairs_lists_projects_and_runs_shell_rpc() -> Result<()> {
    let agent_dir = tempfile::tempdir()?;
    let client_dir = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let agent = AgentState::load(agent_dir.path(), addr)?;
    let proj = agent
        .projects
        .lock()
        .unwrap()
        .add(proj_dir.path(), Some("alpha".into()), false)?;

    let srv_agent = agent.clone();
    let srv = tokio::spawn(async move {
        let _ = serve_on_listener(srv_agent, listener).await;
    });

    let challenge = agent
        .handle_admin(crate::agent::admin_ipc::AdminReq {
            method: "pair".into(),
            params: json!({ "ttl": 120 }),
        })
        .result
        .unwrap();
    let uri = challenge["uri"].as_str().unwrap().to_owned();

    let engine = ClientEngine::load(client_dir.path())?;
    let saved = tokio::task::spawn_blocking({
        let engine = engine.clone();
        move || engine.pair_and_save(&uri, None)
    })
    .await??;
    assert_eq!(saved.host_id, agent.host_id);

    // Wait for auto-connect + project list sync.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let hosts = engine.saved_hosts();
        if hosts.iter().any(|h| h.state == RemoteHostState::Online) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "host did not come online"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // 系统信息随记录保存，重启后离线也能显示对应图标。
    let dir = client_dir.path().to_owned();
    let known = tokio::task::spawn_blocking(move || {
        ClientEngine::load(&dir).map(|engine| engine.saved_hosts().remove(0))
    })
    .await??;
    assert_eq!(known.state, RemoteHostState::Offline);
    assert_eq!(known.os, parse_remote_os(wire::current_os_name()));
    assert_eq!(known.distro, wire::current_distro());

    let res = engine
        .request(&saved.host_id, "workspace.list_projects", json!({}))
        .await?;
    assert_eq!(res["projects"][0]["remoteProjectId"], proj.id);

    // 保持连接时增减共享项目，对端列表自动更新，不必重连。
    let extra_dir = tempfile::tempdir()?;
    let admin = |method: &str, params: Value| {
        agent
            .handle_admin(crate::agent::admin_ipc::AdminReq {
                method: method.into(),
                params,
            })
            .result
            .unwrap()
    };
    let names = |engine: &ClientEngine| {
        let st = engine.state.lock().unwrap();
        let projects = &st.hosts[&saved.host_id].projects;
        projects.iter().map(|p| p.name.clone()).collect::<Vec<_>>()
    };
    let extra = admin(
        "projects.add",
        json!({ "dir": extra_dir.path(), "name": "beta" }),
    );
    for expected in [vec!["alpha", "beta"], vec!["beta"]] {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while names(&engine) != expected {
            assert!(
                std::time::Instant::now() < deadline,
                "expected {expected:?}, got {:?}",
                names(&engine)
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        if expected.len() == 2 {
            admin("projects.remove", json!({ "id": proj.id }));
        }
    }
    assert_eq!(extra["name"], "beta");

    engine.disconnect_host(&saved.host_id);
    srv.abort();
    let _ = tokio::task::spawn_blocking(move || drop(engine)).await;
    Ok(())
}

#[test]
fn pairing_gives_up_before_the_host_calls_the_plugin_unresponsive() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let engine = ClientEngine::load(dir.path())?;
    // 系统会接受连接，但没有人应答握手；另一个是保留的不可达地址。
    let silent = std::net::TcpListener::bind("127.0.0.1:0")?;
    for addr in [silent.local_addr()?.to_string(), "192.0.2.1:7420".into()] {
        let start = std::time::Instant::now();
        assert!(
            engine
                .connect_by_addr(&addr, Some("12345678"), false)
                .is_err()
        );
        assert!(start.elapsed() < Duration::from_millis(4800), "{addr}");
    }
    assert!(engine.saved_hosts().is_empty());
    Ok(())
}

#[tokio::test]
async fn connect_by_addr_normalizes_pairs_with_password_and_honors_read_only() -> Result<()> {
    assert_eq!(
        ClientEngine::normalize_addr("192.168.1.20")?,
        "192.168.1.20:7420"
    );
    assert_eq!(
        ClientEngine::normalize_addr("192.168.1.20:9000")?,
        "192.168.1.20:9000"
    );
    assert_eq!(ClientEngine::normalize_addr("[::1]")?, "[::1]:7420");
    assert_eq!(ClientEngine::normalize_addr("[::1]:8888")?, "[::1]:8888");
    assert_eq!(ClientEngine::normalize_addr("fe80::1")?, "[fe80::1]:7420");

    let agent_dir = tempfile::tempdir()?;
    let client_dir = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let agent = AgentState::load(agent_dir.path(), addr)?;
    let temp_pw = agent.pairing.lock().unwrap().refresh_temp_password();
    let _proj =
        agent
            .projects
            .lock()
            .unwrap()
            .add(proj_dir.path(), Some("ro-proj".into()), false)?;

    let srv_agent = agent.clone();
    let srv = tokio::spawn(async move {
        let _ = serve_on_listener(srv_agent, listener).await;
    });

    let engine = ClientEngine::load(client_dir.path())?;
    let addr_str = addr.to_string();
    let saved = tokio::task::spawn_blocking({
        let engine = engine.clone();
        let addr_str = addr_str.clone();
        let temp_pw = temp_pw.clone();
        move || engine.connect_by_addr(&addr_str, Some(&temp_pw), true)
    })
    .await??;
    assert!(saved.read_only);
    assert!(engine.saved_hosts_detailed()[0].1);

    // Also confirm fixed password pairing works via IP:Port without a pairing URI.
    agent
        .pairing
        .lock()
        .unwrap()
        .set_fixed_password("FixedLAN#2026".into())
        .unwrap();
    let client2_dir = tempfile::tempdir()?;
    let engine2 = ClientEngine::load(client2_dir.path())?;
    let saved2 = tokio::task::spawn_blocking({
        let engine2 = engine2.clone();
        let addr_str = addr_str.clone();
        move || engine2.connect_by_addr(&addr_str, Some("FixedLAN#2026"), false)
    })
    .await??;
    assert!(!saved2.read_only);

    // Reconnecting without password reuses pinned key and flips read_only mode.
    let saved2_ro = tokio::task::spawn_blocking({
        let engine2 = engine2.clone();
        move || engine2.connect_by_addr(&addr_str, None, true)
    })
    .await??;
    assert!(saved2_ro.read_only);

    engine.disconnect_host(&saved.host_id);
    engine2.disconnect_host(&saved2.host_id);
    srv.abort();
    let _ = tokio::task::spawn_blocking(move || {
        drop(engine);
        drop(engine2);
    })
    .await;
    Ok(())
}

/// 主控端改对方的项目，自己的列表随推送更新；对方收回控制权后立即不能再改。
#[tokio::test]
async fn editing_remote_projects_updates_the_controlling_side() -> Result<()> {
    let agent_dir = tempfile::tempdir()?;
    let client_dir = tempfile::tempdir()?;
    let work = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let agent = AgentState::load(agent_dir.path(), listener.local_addr()?)?;
    let server = tokio::spawn(serve_on_listener(agent.clone(), listener));
    let uri = agent
        .handle_admin(crate::agent::admin_ipc::AdminReq {
            method: "pair".into(),
            params: json!({ "ttl": 120 }),
        })
        .result
        .unwrap()["uri"]
        .as_str()
        .unwrap()
        .to_owned();
    let engine = ClientEngine::load(client_dir.path())?;
    let pairing = engine.clone();
    let saved = tokio::task::spawn_blocking(move || pairing.pair_and_save(&uri, None)).await??;
    let until = async |ready: &dyn Fn(&HostRuntime) -> bool| {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !ready(&engine.state.lock().unwrap().hosts[&saved.host_id]) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
    };
    until(&|h| h.features.iter().any(|f| f == "projects.v1")).await?;

    let call = |method: &str, params: Value| engine.request(&saved.host_id, method, params);
    call("project.folder.create", json!({ "path": ["Work"] })).await?;
    let made = call(
        "project.create",
        json!({ "project": {
            "name": "api", "path": work.path(), "group": ["Work"], "tool": "claude",
            "env": { "set": { "DEMO": "value-one" } },
        } }),
    )
    .await?;
    until(&|h| h.projects.len() == 1 && h.folders.len() == 1).await?;
    {
        let st = engine.state.lock().unwrap();
        let host = &st.hosts[&saved.host_id];
        assert_eq!(host.projects[0].group, ["Work"]);
        assert_eq!(host.projects[0].default_tool.as_deref(), Some("claude"));
        assert!(!serde_json::to_string(&host.projects)?.contains("value-one"));
    }
    let id = &made["project"]["id"];
    call("project.remove", json!({ "remoteProjectId": id })).await?;
    // 空目录仍然可见。
    until(&|h| h.projects.is_empty() && h.folders.len() == 1).await?;

    agent.default_read_only.store(true, Ordering::Release);
    let refused = call("project.folder.remove", json!({ "path": ["Work"] })).await;
    let err = refused.unwrap_err();
    assert_eq!(err.code, ErrorCode::ReadOnly as i32);

    engine.disconnect_host(&saved.host_id);
    server.abort();
    tokio::task::spawn_blocking(move || drop(engine)).await?;
    Ok(())
}
