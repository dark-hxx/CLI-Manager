use super::*;
use clim_plugin_sdk::bridge::{
    telemetry::{LogSubscribeReq, LogSubscribeResp},
    terminal_v2::{TerminalOpenMode, TerminalOpenReq, TerminalOpenResp},
};
use std::sync::atomic::Ordering;
use tokio_rustls::TlsConnector;

#[test]
fn cli_refuses_implicit_listen_and_offline_pair_or_sessions() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path().to_string_lossy().into_owned();
    assert!(run_cli(&["serve".into(), "--data-dir".into(), d.clone()]).is_err());
    assert!(run_cli(&["pair".into(), "--data-dir".into(), d.clone()]).is_err());
    assert!(run_cli(&["sessions".into(), "list".into(), "--data-dir".into(), d]).is_err());
}

#[tokio::test]
async fn e2e_pair_mtls_version_mismatch_shell_and_revoke() -> Result<()> {
    let data = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let state = AgentState::load(data.path(), addr)?;
    let proj = state
        .projects
        .lock()
        .unwrap()
        .add(proj_dir.path(), Some("demo".into()), false)?;

    // Start server.
    let srv_state = state.clone();
    let srv_task = tokio::spawn(async move {
        let _ = serve_on_listener(srv_state, listener).await;
    });

    let client_id = IdentityKey::generate();

    // 1. Unauthorized client cannot open STREAM_CONTROL before pairing.
    {
        let (cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
        let tcp = TcpStream::connect(addr).await?;
        let tls = TlsConnector::from(cfg)
            .connect(tls::server_name(), tcp)
            .await?;
        let mut yamux_conn =
            yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
        let mut st = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
        let drive = tokio::spawn(async move {
            while let Some(Ok(_)) =
                std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
            {}
        });
        st.write_all(&[wire::STREAM_CONTROL]).await?;
        wire::write_wire_json(
            &mut st,
            &ClientHello {
                protocol_version: wire::PROTOCOL_VERSION,
                device_name: "attacker".into(),
            },
        )
        .await?;
        let msg: ControlMsg = wire::read_wire_json(&mut st).await?;
        match msg {
            ControlMsg::Error(err) => {
                assert_eq!(err.code, ErrorCode::AuthRevoked as i32);
            }
            other => panic!("expected AuthRevoked error, got {other:?}"),
        }
        assert!(
            wire::read_wire_json::<_, ControlMsg>(&mut st)
                .await
                .is_err()
        );
        drive.abort();
    }

    // 2. Pair using TLS 1.3 tls-exporter channel binding.
    let challenge = state
        .handle_admin(admin_ipc::AdminReq {
            method: "pair".into(),
            params: json!({"ttl": 120}),
        })
        .result
        .unwrap();
    let code = challenge["code"].as_str().unwrap().to_owned();
    let fp = challenge["fingerprint"].as_str().unwrap().to_owned();
    {
        let (cfg, _) = tls::build_client_config(&client_id, None, Some(fp))?;
        let tcp = TcpStream::connect(addr).await?;
        let tls = TlsConnector::from(cfg)
            .connect(tls::server_name(), tcp)
            .await?;
        let ekm = tls::export_ekm_client(tls.get_ref().1)?;
        let proof = tls::compute_pair_proof(
            &code,
            &ekm,
            &state.identity.public_key,
            &client_id.public_key,
        );
        let mut yamux_conn =
            yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
        let mut st = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
        let drive = tokio::spawn(async move {
            while let Some(Ok(_)) =
                std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
            {}
        });
        st.write_all(&[wire::STREAM_PAIR]).await?;
        wire::write_wire_json(
            &mut st,
            &PairReq {
                client_pk: client_id.public_key,
                device_name: "test-laptop".into(),
                proof,
            },
        )
        .await?;
        let resp: PairResp = wire::read_wire_json(&mut st).await?;
        assert!(resp.ok, "{resp:?}");
        drive.abort();
    }

    // 3. Version mismatch returns -32010 PROTOCOL_MISMATCH.
    {
        let (cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
        let tcp = TcpStream::connect(addr).await?;
        let tls = TlsConnector::from(cfg)
            .connect(tls::server_name(), tcp)
            .await?;
        let mut yamux_conn =
            yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
        let mut st = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
        let drive = tokio::spawn(async move {
            while let Some(Ok(_)) =
                std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await
            {}
        });
        st.write_all(&[wire::STREAM_CONTROL]).await?;
        wire::write_wire_json(
            &mut st,
            &ClientHello {
                protocol_version: 999,
                device_name: "test-laptop".into(),
            },
        )
        .await?;
        let msg: ControlMsg = wire::read_wire_json(&mut st).await?;
        assert!(
            matches!(msg, ControlMsg::Error(e) if e.code == ErrorCode::ProtocolMismatch as i32)
        );
        drive.abort();
    }

    // 4. Authorized mTLS session lists projects and gets kicked < 1s on revoke.
    let dev_id = state.devices.lock().unwrap().list()[0].id.clone();
    let (cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
    let tcp = TcpStream::connect(addr).await?;
    let tls = TlsConnector::from(cfg)
        .connect(tls::server_name(), tcp)
        .await?;
    let mut yamux_conn =
        yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
    let mut ctrl = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
    let mut term = std::future::poll_fn(|cx| yamux_conn.poll_new_outbound(cx)).await?;
    let drive = tokio::spawn(async move {
        while let Some(Ok(_)) = std::future::poll_fn(|cx| yamux_conn.poll_next_inbound(cx)).await {}
    });

    ctrl.write_all(&[wire::STREAM_CONTROL]).await?;
    wire::write_wire_json(
        &mut ctrl,
        &ClientHello {
            protocol_version: wire::PROTOCOL_VERSION,
            device_name: "test-laptop".into(),
        },
    )
    .await?;
    let hello: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
    assert!(matches!(hello, ControlMsg::Hello(_)));

    wire::write_wire_json(
        &mut ctrl,
        &WireRpcReq {
            id: 1,
            method: "workspace.list_projects".into(),
            params: json!({}),
            read_only: false,
        },
    )
    .await?;
    let resp: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
    let ControlMsg::Resp(r) = resp else {
        panic!("expected RPC resp");
    };
    assert_eq!(r.result.unwrap()["projects"][0]["remoteProjectId"], proj.id);

    // Open a real shell over STREAM_TERMINAL.
    #[cfg(windows)]
    let shell = "cmd";
    #[cfg(not(windows))]
    let shell = "sh";
    term.write_all(&[wire::STREAM_TERMINAL]).await?;
    wire::write_wire_json(
        &mut term,
        &TerminalOpenReq {
            host_id: state.host_id.clone(),
            remote_project_id: proj.id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: shell.into(),
                resume_native_id: None,
            },
            cols: 100,
            rows: 30,
            read_only: false,
        },
    )
    .await?;
    let open_resp: TerminalOpenResp = wire::read_wire_json(&mut term).await?;
    assert!(open_resp.writable);

    // Revoke device and confirm active connection closes within 1s.
    let t0 = std::time::Instant::now();
    let revoked = state.handle_admin(admin_ipc::AdminReq {
        method: "devices.revoke".into(),
        params: json!({ "id": dev_id }),
    });
    assert!(revoked.ok);
    let read_res = tokio::time::timeout(
        Duration::from_secs(1),
        wire::read_wire_json::<_, ControlMsg>(&mut ctrl),
    )
    .await;
    assert!(read_res.is_ok(), "revoke took > 1s to drop connection");
    assert!(read_res.unwrap().is_err());
    assert!(t0.elapsed() < Duration::from_secs(1));

    // Cleanup spawned shell session and background tasks.
    let _ = state.ptys.lock().unwrap().kill(&open_resp.session_id);
    drive.abort();
    srv_task.abort();
    Ok(())
}

#[tokio::test]
async fn admin_shutdown_stops_listener_gracefully() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let state = AgentState::load(dir.path(), addr)?;
    let srv_state = state.clone();
    let srv_task = tokio::spawn(async move { serve_on_listener(srv_state, listener).await });

    let resp = state.handle_admin(admin_ipc::AdminReq {
        method: "shutdown".into(),
        params: json!({}),
    });
    assert!(resp.ok);
    let res = tokio::time::timeout(Duration::from_secs(2), srv_task).await?;
    res??;
    Ok(())
}

#[tokio::test]
async fn e2e_wire_is_tls13_ciphertext_with_no_plaintext_leaks() -> Result<()> {
    let agent_dir = tempfile::tempdir()?;
    let client_dir = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;

    let backend = TcpListener::bind("127.0.0.1:0").await?;
    let backend_addr = backend.local_addr()?;
    let proxy = TcpListener::bind("127.0.0.1:0").await?;
    let proxy_addr = proxy.local_addr()?;

    let state = AgentState::load(agent_dir.path(), proxy_addr)?;
    let secret_proj = "SENTINEL_SECRET_KEY_998877";
    state
        .projects
        .lock()
        .unwrap()
        .add(proj_dir.path(), Some(secret_proj.into()), false)?;

    let srv_state = state.clone();
    let srv_task = tokio::spawn(async move { serve_on_listener(srv_state, backend).await });

    let captured = Arc::new(Mutex::new(Vec::<u8>::new()));
    let cap_c = captured.clone();
    let proxy_task = tokio::spawn(async move {
        while let Ok((mut inc, _)) = proxy.accept().await {
            let Ok(mut out) = TcpStream::connect(backend_addr).await else {
                break;
            };
            let cap_up = cap_c.clone();
            let cap_dn = cap_c.clone();
            let (mut ir, mut iw) = inc.split();
            let (mut or, mut ow) = out.split();
            let mut buf1 = [0u8; 8192];
            let mut buf2 = [0u8; 8192];
            loop {
                tokio::select! {
                    n = tokio::io::AsyncReadExt::read(&mut ir, &mut buf1) => {
                        let Ok(n) = n else { break };
                        if n == 0 { break; }
                        cap_up.lock().unwrap().extend_from_slice(&buf1[..n]);
                        if tokio::io::AsyncWriteExt::write_all(&mut ow, &buf1[..n]).await.is_err() { break; }
                    }
                    n = tokio::io::AsyncReadExt::read(&mut or, &mut buf2) => {
                        let Ok(n) = n else { break };
                        if n == 0 { break; }
                        cap_dn.lock().unwrap().extend_from_slice(&buf2[..n]);
                        if tokio::io::AsyncWriteExt::write_all(&mut iw, &buf2[..n]).await.is_err() { break; }
                    }
                }
            }
        }
    });

    let pair_info = state
        .handle_admin(admin_ipc::AdminReq {
            method: "pair".into(),
            params: json!({ "ttl": 120 }),
        })
        .result
        .unwrap();
    let code = pair_info["code"].as_str().unwrap().to_owned();
    let uri = pair_info["uri"].as_str().unwrap().to_owned();

    let engine = crate::client::ClientEngine::load(client_dir.path())?;
    let saved = tokio::task::spawn_blocking({
        let engine = engine.clone();
        move || engine.pair_and_save(&uri, None)
    })
    .await??;

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        if engine
            .saved_hosts()
            .iter()
            .any(|h| h.state == clim_plugin_sdk::bridge::workspace::RemoteHostState::Online)
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "client did not come online"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let res = engine
        .request(&saved.host_id, "workspace.list_projects", json!({}))
        .await?;
    assert_eq!(res["projects"][0]["name"], secret_proj);

    let raw = captured.lock().unwrap().clone();
    assert!(!raw.is_empty(), "expected captured TLS wire bytes");
    for needle in [
        secret_proj.as_bytes(),
        code.as_bytes(),
        b"workspace.list_projects",
        b"remoteProjectId",
    ] {
        assert!(
            !raw.windows(needle.len()).any(|w| w == needle),
            "plaintext leaked on TCP wire: {:?}",
            String::from_utf8_lossy(needle)
        );
    }

    engine.disconnect_host(&saved.host_id);
    let _ = tokio::task::spawn_blocking(move || drop(engine)).await;
    proxy_task.abort();
    srv_task.abort();
    Ok(())
}

#[tokio::test]
async fn e2e_stream_log_tail_and_bulk_attachment_image_flows() -> Result<()> {
    let agent_dir = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let state = AgentState::load(agent_dir.path(), addr)?;
    let proj = state
        .projects
        .lock()
        .unwrap()
        .add(proj_dir.path(), Some("media".into()), false)?;

    let client_id = IdentityKey::load_or_create(&agent_dir.path().join("client.key"))?;
    state
        .devices
        .lock()
        .unwrap()
        .register(client_id.public_key, "tester")?;

    let srv_state = state.clone();
    let srv_task = tokio::spawn(async move { serve_on_listener(srv_state, listener).await });

    let (tls_cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
    let connector = tokio_rustls::TlsConnector::from(tls_cfg);
    let tcp = TcpStream::connect(addr).await?;
    let tls = connector.connect(tls::server_name(), tcp).await?;
    let mut conn =
        yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
    let (tx, mut rx) =
        tokio::sync::mpsc::unbounded_channel::<tokio::sync::oneshot::Sender<yamux::Stream>>();
    let driver = tokio::spawn(async move {
        loop {
            tokio::select! {
                req = rx.recv() => {
                    let Some(reply) = req else { break };
                    if let Ok(s) = std::future::poll_fn(|cx| conn.poll_new_outbound(cx)).await {
                        let _ = reply.send(s);
                    }
                }
                ev = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)) => {
                    if !matches!(ev, Some(Ok(_))) { break; }
                }
            }
        }
    });
    let open =
        |tx: &tokio::sync::mpsc::UnboundedSender<tokio::sync::oneshot::Sender<yamux::Stream>>| {
            let tx = tx.clone();
            async move {
                let (otx, orx) = tokio::sync::oneshot::channel();
                tx.send(otx).unwrap();
                orx.await.unwrap()
            }
        };

    // 1. Spawn a real shell session so we have a valid session_id for bulk + log tail.
    let mut term = open(&tx).await;
    term.write_all(&[wire::STREAM_TERMINAL]).await?;
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    wire::write_wire_json(
        &mut term,
        &TerminalOpenReq {
            host_id: state.host_id.clone(),
            remote_project_id: proj.id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: shell.into(),
                resume_native_id: None,
            },
            cols: 80,
            rows: 24,
            read_only: false,
        },
    )
    .await?;
    let open_resp: TerminalOpenResp = wire::read_wire_json(&mut term).await?;
    let sid = open_resp.session_id;

    // 2. Upload valid PNG via STREAM_BULK (0x04) and fetch it back identically.
    let sample_png = b"\x89PNG\r\n\x1a\nclim-remote-test-payload".to_vec();
    let mut up = open(&tx).await;
    up.write_all(&[wire::STREAM_BULK]).await?;
    wire::write_wire_json(
        &mut up,
        &json!({ "op": "upload_attachment", "sessionId": sid, "name": "shot.png" }),
    )
    .await?;
    let mut frame = vec![wire::BULK_FLAG_END];
    frame.extend_from_slice(&sample_png);
    wire::write_wire_frame(&mut up, &frame).await?;
    let up_resp: Value = wire::read_wire_json(&mut up).await?;
    assert_eq!(up_resp["ok"], true);
    let remote_path = up_resp["remotePath"].as_str().unwrap().to_owned();
    assert!(Path::new(&remote_path).is_file());

    // 3. Fetch back using the filename inside session tmp dir.
    let fname = Path::new(&remote_path)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let mut fetch = open(&tx).await;
    fetch.write_all(&[wire::STREAM_BULK]).await?;
    wire::write_wire_json(
        &mut fetch,
        &json!({
            "op": "fetch_transcript_image",
            "remoteProjectId": proj.id,
            "sessionId": sid,
            "refKey": fname,
        }),
    )
    .await?;
    let fetch_hdr: Value = wire::read_wire_json(&mut fetch).await?;
    assert_eq!(fetch_hdr["ok"], true);
    let fetched = wire::read_wire_frame(&mut fetch).await?;
    assert_eq!(fetched[0], wire::BULK_FLAG_END);
    assert_eq!(&fetched[1..], sample_png.as_slice());

    // 4. Reject path traversal on fetch_transcript_image.
    let mut bad_fetch = open(&tx).await;
    bad_fetch.write_all(&[wire::STREAM_BULK]).await?;
    wire::write_wire_json(
        &mut bad_fetch,
        &json!({
            "op": "fetch_transcript_image",
            "remoteProjectId": proj.id,
            "sessionId": sid,
            "refKey": "../outside.png",
        }),
    )
    .await?;
    let bad_hdr: Value = wire::read_wire_json(&mut bad_fetch).await?;
    assert_eq!(bad_hdr["ok"], false);
    assert_eq!(bad_hdr["error"]["code"], ErrorCode::PathForbidden as i32);

    // 5. Subscribe STREAM_LOG_TAIL (0x03) and verify acceptance.
    let mut log_s = open(&tx).await;
    log_s.write_all(&[wire::STREAM_LOG_TAIL]).await?;
    wire::write_wire_json(
        &mut log_s,
        &LogSubscribeReq {
            host_id: state.host_id.clone(),
            session_id: sid.clone(),
            tool: "claude".into(),
            native_hint: None,
        },
    )
    .await?;
    let sub_resp: LogSubscribeResp = wire::read_wire_json(&mut log_s).await?;
    assert!(sub_resp.accepted);

    // 6. Terminate session and verify temporary attachment directory is cleaned up.
    let mut ctrl = open(&tx).await;
    ctrl.write_all(&[wire::STREAM_CONTROL]).await?;
    wire::write_wire_json(
        &mut ctrl,
        &ClientHello {
            protocol_version: wire::PROTOCOL_VERSION,
            device_name: "tester".into(),
        },
    )
    .await?;
    let _: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
    wire::write_wire_json(
        &mut ctrl,
        &WireRpcReq {
            id: 1,
            method: "workspace.terminate_session".into(),
            params: json!({ "sessionId": sid }),
            read_only: false,
        },
    )
    .await?;
    let term_resp: ControlMsg = wire::read_wire_json(&mut ctrl).await?;
    assert!(matches!(term_resp, ControlMsg::Resp(r) if r.error.is_none()));
    assert!(
        !Path::new(&remote_path).exists(),
        "session tmp attachment must be deleted"
    );

    driver.abort();
    srv_task.abort();
    Ok(())
}

#[test]
fn e2e_terminal_reconnect_delta_truncation_and_2mb_burst() {
    let mut ring = pty::RingBuffer::new(pty::RING_CAPACITY);
    // Case 1: 100 KiB delta reconnect -> lossless, truncated = false.
    let a = vec![b'A'; 100 * 1024];
    let acked = ring.push(&a);
    let b = vec![b'B'; 100 * 1024];
    ring.push(&b);
    let (replay, truncated) = ring.slice_from(acked);
    assert!(!truncated);
    assert_eq!(replay.len(), b.len());
    assert!(replay.iter().all(|&c| c == b'B'));

    // Case 2: > 2 MiB burst overflow -> truncated = true, latest 512 KiB retained.
    let burst = vec![b'Z'; 2 * 1024 * 1024 + 1234];
    ring.push(&burst);
    let (replay2, truncated2) = ring.slice_from(acked);
    assert!(truncated2);
    assert_eq!(replay2.len(), pty::RING_CAPACITY);
    assert!(replay2.iter().all(|&c| c == b'Z'));
}

#[tokio::test]
async fn server_enforces_read_only_and_blocks_takeover_for_device_or_global_policy() -> Result<()> {
    let agent_dir = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let state = AgentState::load(agent_dir.path(), addr)?;
    let proj =
        state
            .projects
            .lock()
            .unwrap()
            .add(proj_dir.path(), Some("perm-proj".into()), false)?;
    let client_id = crate::tls::IdentityKey::load_or_create(&agent_dir.path().join("c.key"))?;
    let dev = state
        .devices
        .lock()
        .unwrap()
        .register(client_id.public_key, "viewer")?;
    let srv_state = state.clone();
    let srv_task = tokio::spawn(async move {
        let _ = serve_on_listener(srv_state, listener).await;
    });

    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    // 会话由本机启动，「仅观看」设备只能接入。
    let session = state
        .ptys
        .lock()
        .unwrap()
        .spawn(
            proj.id.clone(),
            proj_dir.path(),
            shell.into(),
            80,
            24,
            Default::default(),
        )?
        .session_id
        .clone();
    // Global read-only policy denies writer grant and blocks 'K' takeover.
    state.default_read_only.store(true, Ordering::Release);
    let (cfg, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
    let tcp = TcpStream::connect(addr).await?;
    let tls = TlsConnector::from(cfg)
        .connect(tls::server_name(), tcp)
        .await?;
    let mut conn =
        yamux::Connection::new(tls.compat(), yamux::Config::default(), yamux::Mode::Client);
    let mut term = std::future::poll_fn(|cx| conn.poll_new_outbound(cx)).await?;
    let driver = tokio::spawn(async move {
        while let Some(Ok(_)) = std::future::poll_fn(|cx| conn.poll_next_inbound(cx)).await {}
    });
    term.write_all(&[wire::STREAM_TERMINAL]).await?;
    wire::write_wire_json(
        &mut term,
        &TerminalOpenReq {
            host_id: state.host_id.clone(),
            remote_project_id: proj.id.clone(),
            mode: TerminalOpenMode::Attach {
                session_id: session.clone(),
                last_acked_seq: 0,
            },
            cols: 80,
            rows: 24,
            read_only: false,
        },
    )
    .await?;
    let open_resp: TerminalOpenResp = wire::read_wire_json(&mut term).await?;
    assert!(!open_resp.writable, "global read-only must deny writer");
    wire::write_wire_frame(&mut term, b"K").await?;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    let mut saw_denied = false;
    while tokio::time::Instant::now() < deadline {
        let f = tokio::time::timeout(Duration::from_secs(2), wire::read_wire_frame(&mut term))
            .await??;
        if f == vec![b'C', 0] {
            saw_denied = true;
            break;
        }
    }
    assert!(saw_denied, "server must reject K takeover with C(0)");
    let _ = wire::write_wire_frame(&mut term, b"D").await;
    driver.abort();

    // Device-level read-only also denies writer when global policy is RW.
    state.default_read_only.store(false, Ordering::Release);
    state.devices.lock().unwrap().set_read_only(&dev.id, true)?;
    let (cfg2, _) = tls::build_client_config(&client_id, Some(state.identity.public_key), None)?;
    let tcp2 = TcpStream::connect(addr).await?;
    let tls2 = TlsConnector::from(cfg2)
        .connect(tls::server_name(), tcp2)
        .await?;
    let mut conn2 =
        yamux::Connection::new(tls2.compat(), yamux::Config::default(), yamux::Mode::Client);
    let mut term2 = std::future::poll_fn(|cx| conn2.poll_new_outbound(cx)).await?;
    let driver2 = tokio::spawn(async move {
        while let Some(Ok(_)) = std::future::poll_fn(|cx| conn2.poll_next_inbound(cx)).await {}
    });
    term2.write_all(&[wire::STREAM_TERMINAL]).await?;
    wire::write_wire_json(
        &mut term2,
        &TerminalOpenReq {
            host_id: state.host_id.clone(),
            remote_project_id: proj.id,
            mode: TerminalOpenMode::Attach {
                session_id: open_resp.session_id,
                last_acked_seq: 0,
            },
            cols: 80,
            rows: 24,
            read_only: false,
        },
    )
    .await?;
    let resp2: TerminalOpenResp = wire::read_wire_json(&mut term2).await?;
    assert!(!resp2.writable, "per-device read-only must deny writer");
    let _ = wire::write_wire_frame(&mut term2, b"T").await;
    let _ = state.ptys.lock().unwrap().kill(&session);
    driver2.abort();
    srv_task.abort();
    Ok(())
}
