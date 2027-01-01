use super::*;
use std::io::Write;

const ROOT: &str = "12345678-1234-1234-1234-123456789abc";

fn write_rows(path: &Path, rows: &[Value]) -> io::Result<()> {
    let mut file = File::create(path)?;
    for row in rows {
        writeln!(file, "{row}")?;
    }
    Ok(())
}

fn fixture(root: &Path, tool: Tool) -> Source {
    let cwd = root.join("project with 空格");
    let file = if tool == Tool::Claude {
        root.join(format!("{ROOT}.jsonl"))
    } else {
        root.join(format!("rollout-2026-12-15T12-00-01-{ROOT}.jsonl"))
    };
    Source {
        tool,
        root: root.into(),
        cwd,
        parent: ROOT.into(),
        file,
    }
}

fn codex_meta(source: &Source, id: &str, parent: Option<&str>) -> Value {
    json!({"type":"session_meta","payload":{
        "id":id, "cwd":source.cwd,"parent_thread_id":parent,
        "base_instructions":"SYNTHETIC_PRIVATE",
        "timestamp":"2026-12-15T00:00:00Z"
    }})
}

fn reply() -> Value {
    json!({"type":"response_item","payload":{"type":"message","role":"assistant",
        "content":[{"type":"output_text","text":"好的"}]}})
}

fn codex_source(dir: &Path) -> io::Result<Source> {
    let source = fixture(dir, Tool::Codex);
    write_rows(&source.file, &[codex_meta(&source, ROOT, None)])?;
    Ok(source)
}

#[cfg(target_os = "macos")]
#[test]
fn mac_subagent_verifies_system_alias_and_rejects_linked_transcripts() -> io::Result<()> {
    let tmp = tempfile::tempdir_in("/tmp")?;
    let mut source = codex_source(tmp.path())?;
    source.cwd = crate::platform::paths::physical(&source.cwd).unwrap();
    verified_parent(&source)?;
    let alias = tmp.path().join("alias");
    fs::hard_link(&source.file, &alias)?;
    assert!(verified_parent(&source).is_err());
    fs::remove_file(&source.file)?;
    std::os::unix::fs::symlink(alias, &source.file)?;
    assert!(verified_parent(&source).is_err());
    Ok(())
}

#[test]
fn locate_requires_unique_filename_id_and_project() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let mut source = codex_source(root.path())?;
    let dated = root.path().join("2026/12/15");
    fs::create_dir_all(&dated)?;
    let moved = dated.join(source.file.file_name().unwrap());
    fs::rename(&source.file, &moved)?;
    source.file = moved;
    let locate_here = || locate(Tool::Codex, root.path(), &source.cwd, ROOT, || true);
    assert_eq!(locate_here()?, source);
    assert!(locate(Tool::Codex, root.path(), root.path(), ROOT, || true).is_err());
    assert!(locate(Tool::Codex, root.path(), &source.cwd, "../", || true).is_err());
    assert!(matches!(discover(&source, || false), Err(e) if e.kind() == ErrorKind::Interrupted));
    let copy = root.path().join(source.file.file_name().unwrap());
    fs::copy(&source.file, copy)?;
    assert!(locate_here().is_err());
    write_rows(&source.file, &[codex_meta(&source, "wrong", None)])?;
    assert!(discover(&source, || true).is_err());
    Ok(())
}

#[test]
fn codex_nested_edges_require_unambiguous_evidence_at_open() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = codex_source(dir.path())?;
    let parent = dir.path().join("rollout-review.jsonl");
    let nested = dir.path().join("rollout-worker.jsonl");
    let mut meta = codex_meta(&source, "review", None);
    meta["payload"]["source"] = json!({"subagent":{"thread_spawn":{
        "parent_thread_id":ROOT, "agent_path":"/root/reviewer"
    }}});
    write_rows(&parent, &[meta, reply()])?;
    write_rows(
        &nested,
        &[codex_meta(&source, "worker", Some("review")), reply()],
    )?;
    for (id, owner) in [("other", "wrong"), ("self", "self"), ("a", "b"), ("b", "a")] {
        write_rows(
            &dir.path().join(format!("rollout-{id}.jsonl")),
            &[codex_meta(&source, id, Some(owner)), reply()],
        )?;
    }
    let mut wrong = codex_meta(&source, "wrongdir", Some(ROOT));
    wrong["payload"]["cwd"] = json!(dir.path());
    write_rows(
        &dir.path().join("rollout-wrongdir.jsonl"),
        &[wrong, reply()],
    )?;
    let mut conflict = codex_meta(&source, "conflict", Some(ROOT));
    conflict["payload"]["source"] =
        json!({"subagent":{"thread_spawn":{"parent_thread_id":"different"}}});
    write_rows(
        &dir.path().join("rollout-conflict.jsonl"),
        &[conflict, reply()],
    )?;
    let children = discover(&source, || true)?.items;
    assert_eq!(children.len(), 2);
    assert_eq!(children[0].name, "reviewer");
    assert_eq!(children[1].parent, "review");
    assert!(read(&source, &children[1])?.1.contains("好的"));
    write_rows(
        &parent,
        &[codex_meta(&source, "review", Some("other")), reply()],
    )?;
    assert!(read(&source, &children[1]).is_err());
    let other = tempfile::tempdir()?;
    let mut forged = children[0].clone();
    forged.file = other.path().join("rollout-review.jsonl");
    write_rows(
        &forged.file,
        &[codex_meta(&source, "review", Some(ROOT)), reply()],
    )?;
    assert!(read(&source, &forged).is_err());
    Ok(())
}

#[test]
fn codex_complete_lines_only_and_reopened_after_append_or_shrink() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = codex_source(dir.path())?;
    let path = dir.path().join("rollout-agent.jsonl");
    let meta = codex_meta(&source, "agent", Some(ROOT));
    let end = json!({"type":"event_msg","payload":{"type":"task_complete"}});
    let duplicate =
        json!({"type":"event_msg","payload":{"type":"agent_message","message":"event only"}});
    write_rows(&path, &[meta.clone(), end.clone(), duplicate])?;
    let mut append = File::options().append(true).open(&path)?;
    write!(append, "{}", reply())?;
    assert!(discover(&source, || true)?.items.is_empty());
    writeln!(append)?;
    let child = discover(&source, || true)?.items.remove(0);
    assert!(!child.ended);
    writeln!(append, "{end}")?;
    write!(append, "{{\"partial\":")?;
    let (head, body, clipped) = read(&source, &child)?;
    assert!(head.is_empty() && !clipped);
    assert!(body.ends_with('\n') && !body.contains("partial"));
    assert!(discover(&source, || true)?.items[0].ended);
    drop(append);
    write_rows(&path, &[meta, reply()])?;
    assert!(!read(&source, &child)?.1.contains("task_complete"));
    write_rows(&source.file, &[codex_meta(&source, "another", None)])?;
    assert!(read(&source, &child).is_err());
    Ok(())
}

#[test]
fn codex_bounded_tail_keeps_only_projected_identity_and_full_utf8_records() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = codex_source(dir.path())?;
    let path = dir.path().join("rollout-agent.jsonl");
    let mut meta = codex_meta(&source, "agent", Some(ROOT));
    meta["payload"]["agent_path"] = json!("/root/agent");
    write_rows(
        &path,
        &[
            meta,
            json!({"padding":"密".repeat(PREVIEW as usize / 3 + 1)}),
            reply(),
        ],
    )?;
    let item = discover(&source, || true)?.items.remove(0);
    let (head, body, cropped) = read(&source, &item)?;
    assert!(cropped && head.contains("/root/agent") && head.contains(ROOT));
    assert!(!head.contains("SYNTHETIC_PRIVATE") && !head.contains("cwd"));
    assert_eq!(body, format!("{}\n", reply()));
    fs::write(&path, vec![b' '; HEADER as usize + 1])?;
    let listing = discover(&source, || true)?;
    assert!(listing.items.is_empty() && listing.limited);
    assert!(read(&source, &item).is_err());
    Ok(())
}

#[test]
fn claude_subdirectory_and_matching_message_scope() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = fixture(dir.path(), Tool::Claude);
    let parent =
        json!({"type":"user","sessionId":ROOT,"cwd":source.cwd,"message":{"content":"parent"}});
    write_rows(&source.file, &[parent])?;
    assert_eq!(
        locate(Tool::Claude, dir.path(), &source.cwd, ROOT, || true)?,
        source
    );
    assert!(discover(&source, || true)?.items.is_empty());
    let children = claude_directory(&source);
    fs::create_dir_all(&children)?;
    let file = children.join("agent-good.jsonl");
    let msg = json!({"type":"assistant","sessionId":ROOT,"cwd":source.cwd,"isSidechain":true,
        "agentId":"good","message":{"content":"answer","stop_reason":"end_turn"}});
    write_rows(&file, std::slice::from_ref(&msg))?;
    write_rows(
        &children.join("agent-bad.jsonl"),
        std::slice::from_ref(&msg),
    )?;
    let items = discover(&source, || true)?.items;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id, "good");
    assert!(items[0].ended);
    assert!(read(&source, &items[0])?.1.contains("answer"));
    let mut wrong = msg.clone();
    wrong["sessionId"] = json!("other");
    write_rows(&file, &[msg, wrong])?;
    assert!(discover(&source, || true)?.items.is_empty());
    assert!(read(&source, &items[0]).is_err());
    Ok(())
}

#[test]
fn candidate_scan_is_bounded() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = codex_source(dir.path())?;
    for n in 0..=MAX_FILES {
        File::create(dir.path().join(format!("rollout-{n}.jsonl")))?;
    }
    let listing = discover(&source, || true)?;
    assert!(listing.items.is_empty() && listing.limited);
    Ok(())
}

#[test]
fn oversized_first_message_links_by_attachments_but_stays_unresumable() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let source = fixture(dir.path(), Tool::Claude);
    let locate_here = || locate(Tool::Claude, dir.path(), &source.cwd, ROOT, || true);
    let mode = json!({"type":"mode","sessionId":ROOT});
    let note = |id: &str, cwd: &Path| json!({"type":"attachment","sessionId":id,"cwd":cwd});
    let good = note(ROOT, &source.cwd);
    let large = json!({"type":"user","sessionId":ROOT,"cwd":source.cwd,
        "message":{"content":"x".repeat(HEADER as usize)}});
    write_rows(&source.file, &[mode.clone(), good.clone(), large.clone()])?;
    assert_eq!(locate_here()?, source);
    assert!(discover(&source, || true)?.items.is_empty());
    assert!(verified_parent(&source).is_err() && oversized_parent(&source));
    for rows in [
        vec![mode, large.clone()],
        vec![note("other", &source.cwd), large.clone()],
        vec![note(ROOT, dir.path()), large.clone()],
        vec![good.clone(), note("other", &source.cwd), large],
    ] {
        write_rows(&source.file, &rows)?;
        assert!(locate_here().is_err());
    }
    // 首条消息正常时仍以消息为准，附件不能替它担保。
    let wrong = json!({"type":"user","sessionId":"other","cwd":source.cwd});
    write_rows(&source.file, &[good, wrong])?;
    assert!(locate_here().is_err() && !oversized_parent(&source));
    Ok(())
}

#[test]
fn locates_extra_live_cli_sessions_within_their_roots() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let cwd = dir.path().join("project");
    fs::create_dir_all(&cwd)?;

    // Antigravity
    let agy_root = dir.path().join("antigravity-cli");
    let agy_file = agy_root
        .join("brain")
        .join(ROOT)
        .join(".system_generated/logs/transcript.jsonl");
    fs::create_dir_all(agy_file.parent().unwrap())?;
    fs::write(&agy_file, "{}\n")?;
    let found = locate(Tool::Agy, &agy_root, &cwd, ROOT, || true)?;
    assert_eq!(found.file, agy_file);
    assert!(discover(&found, || true)?.items.is_empty());

    // Kimi
    let kimi_root = dir.path().join("kimi");
    let kimi_file = kimi_root.join("sessions/work1/kimi-01/agents/main/wire.jsonl");
    fs::create_dir_all(kimi_file.parent().unwrap())?;
    fs::write(&kimi_file, "{}\n")?;
    let found = locate(Tool::Kimi, &kimi_root, &cwd, "kimi-01", || true)?;
    assert_eq!(found.file, kimi_file);

    // Grok
    let grok_root = dir.path().join("grok");
    let grok_file = grok_root.join("sessions/g1/updates.jsonl");
    fs::create_dir_all(grok_file.parent().unwrap())?;
    fs::write(&grok_file, "{}\n")?;
    let found = locate(Tool::Grok, &grok_root, &cwd, "g1", || true)?;
    assert_eq!(found.file, grok_file);

    // Pi
    let pi_root = dir.path().join("pi");
    let pi_file = pi_root.join("sessions/work/2026-12-27_pi-99.jsonl");
    fs::create_dir_all(pi_file.parent().unwrap())?;
    fs::write(&pi_file, "{\"type\":\"session\",\"id\":\"pi-99\"}\n")?;
    let found = locate(Tool::Pi, &pi_root, &cwd, "pi-99", || true)?;
    assert_eq!(found.file, pi_file);

    // OpenCode
    let oc_db = dir.path().join("opencode.db");
    fs::write(&oc_db, b"")?;
    let found = locate(Tool::OpenCode, &oc_db, &cwd, "ses_Demo123", || true)?;
    assert_eq!(found.file, oc_db);
    assert!(locate(Tool::OpenCode, &oc_db, &cwd, "invalid", || true).is_err());

    Ok(())
}

#[test]
fn wsl_claude_folder_and_same_cwd_handle_mnt_and_unc_paths() {
    crate::wsl::mounts::fixture();
    let wsl_projects = Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\alice\.claude\projects");
    let wsl_log =
        Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\alice\.codex\sessions\2026\01\01\r.jsonl");

    assert_eq!(
        claude_folder(wsl_projects, Path::new(r"E:\Projects\Src\op-server")),
        Some(wsl_projects.join("-mnt-e-Projects-Src-op-server"))
    );
    assert_eq!(
        claude_folder(
            wsl_projects,
            Path::new(r"\\wsl.localhost\Ubuntu-24.04\mnt\e\Projects\Src\op-server")
        ),
        Some(wsl_projects.join("-mnt-e-Projects-Src-op-server"))
    );
    assert_eq!(
        claude_folder(
            wsl_projects,
            Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\alice\repo")
        ),
        Some(wsl_projects.join("-home-alice-repo"))
    );

    assert!(same_cwd(
        "/mnt/e/Projects/Src/op-server",
        wsl_log,
        Path::new(r"\\wsl.localhost\Ubuntu-24.04\mnt\e\Projects\Src\op-server")
    ));
    assert!(same_cwd(
        "/mnt/e/Projects/Src/op-server",
        wsl_log,
        Path::new(r"E:\Projects\Src\op-server")
    ));
    assert!(same_cwd(
        "/home/alice/repo",
        wsl_log,
        Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\alice\repo")
    ));
    assert!(!same_cwd(
        "/home/alice/other",
        wsl_log,
        Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\alice\repo")
    ));
}
