use super::*;

fn demo(command: &str) -> Servers {
    BTreeMap::from([(
        "demo".into(),
        Server {
            command: command.into(),
            args: vec![r"C:\路径\demo.js".into(), "--local".into()],
        },
    )])
}

#[test]
fn resolves_environment_and_explicit_cli_home_separately() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join(".claude");
    assert_eq!(
        config_path(Tool::Claude, &dir, true),
        dir.join(".claude.json")
    );
    let auto = if std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
        dir.join(".claude.json")
    } else {
        tmp.path().join(".claude.json")
    };
    assert_eq!(config_path(Tool::Claude, &dir, false), auto);
    let codex = tmp.path().join(".codex");
    assert_eq!(
        config_path(Tool::Codex, &codex, false),
        codex.join("config.toml")
    );
    assert!(!valid_target(Tool::Claude, &dir.join("settings.json")));
    assert!(!valid_target(Tool::Cmd, &dir.join(".claude.json")));
    assert!(!valid_target(Tool::Codex, Path::new("../config.toml")));
    Ok(())
}

#[test]
fn projection_refuses_duplicates_external_names_and_explicit_disables() {
    for (tool, source) in [
        (Tool::Claude, r#"{"mcpServers":{},"mcpServers":{}}"#),
        (Tool::Claude, r#"{"settings":[{"a":3,"\u0061":2}]}"#),
        (Tool::Claude, r#"{"mcpServers":1}"#),
        (Tool::Codex, "a = true\na = false\n"),
        (Tool::Codex, "mcp_servers = 'not a table'"),
    ] {
        assert!(matches!(
            format::project(
                tool,
                Some(source.as_bytes()),
                &Servers::new(),
                &demo("node")
            ),
            Err(Issue::Format)
        ));
    }
    for (tool, source) in [
        (
            Tool::Claude,
            r#"{"mcpServers":{"demo":{"command":"node"}}}"#,
        ),
        (Tool::Claude, r#"{"disabledMcpServers":["demo"]}"#),
        (Tool::Codex, "[mcp_servers.demo]\ncommand = 'node'\n"),
        (Tool::Codex, "disabled_mcp_servers=['demo']"),
    ] {
        assert!(matches!(
            format::project(
                tool,
                Some(source.as_bytes()),
                &Servers::new(),
                &demo("node")
            ),
            Err(Issue::Changed)
        ));
    }
    for tool in [Tool::Claude, Tool::Codex] {
        let new = demo("node");
        let existing = format::project(tool, None, &Servers::new(), &new)
            .unwrap()
            .unwrap();
        // 同名同值也不是 FarDock 已经写入过的证据。
        assert!(matches!(
            format::project(tool, Some(&existing), &Servers::new(), &new),
            Err(Issue::Changed)
        ));
    }
}

#[test]
fn toml_preserves_comments_foreign_entries_and_quoted_keys() {
    let source =
        "# keep\nmodel = 'default'\n[mcp_servers.external]\ncommand='external' # unmanaged\n";
    let mut desired = demo("node");
    desired.insert(
        "local.dev".into(),
        Server {
            command: "tool".into(),
            args: Vec::new(),
        },
    );
    for input in [
        source,
        "mcp_servers = { external = { command = 'external' } }\n",
    ] {
        let edited = format::project(
            Tool::Codex,
            Some(input.as_bytes()),
            &Servers::new(),
            &desired,
        )
        .unwrap()
        .unwrap();
        let edited = std::str::from_utf8(&edited).unwrap();
        if input == source {
            assert!(edited.contains("# keep") && edited.contains("command='external' # unmanaged"));
        }
        let parsed = edited.parse::<toml::Table>().unwrap();
        assert_eq!(
            parsed["mcp_servers"]["external"]["command"].as_str(),
            Some("external")
        );
        assert!(
            parsed["mcp_servers"]["local.dev"]["args"]
                .as_array()
                .unwrap()
                .is_empty()
        );
        let removed = format::project(
            Tool::Codex,
            Some(edited.as_bytes()),
            &desired,
            &Servers::new(),
        )
        .unwrap()
        .unwrap();
        let parsed = std::str::from_utf8(&removed)
            .unwrap()
            .parse::<toml::Table>()
            .unwrap();
        assert_eq!(parsed["mcp_servers"].as_table().unwrap().len(), 1);
        assert_eq!(
            parsed["mcp_servers"]["external"]["command"].as_str(),
            Some("external")
        );
    }
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn standalone_preview_uses_real_target_but_never_exposes_its_contents() -> anyhow::Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    for (tool, original, marker) in [
        (
            Tool::Claude,
            r#"{"secret":"foreign-only","mcpServers":{"other":{}}}"#,
            "mcpServers",
        ),
        (
            Tool::Codex,
            "secret = 'foreign-only'\n[mcp_servers.other]\ncommand='existing'\n",
            "[mcp_servers.demo]",
        ),
    ] {
        let path = config_path(tool, tmp.path(), true);
        let empty = inspect(tool, path.clone(), State::default(), Servers::new()).unwrap();
        assert!(
            empty.fingerprint.is_none()
                && empty.content.is_empty()
                && !empty.changed
                && !path.exists()
        );
        fs::write(&path, original)?;
        let view = inspect(tool, path.clone(), State::default(), demo("local-tool")).unwrap();
        assert!(view.changed && view.selected == 1 && view.fingerprint.unwrap().len() == 16);
        assert!(view.content.contains(marker) && view.content.contains("local-tool"));
        assert!(!view.content.contains("foreign-only") && !view.content.contains("other"));
        let external =
            Servers::from([("other".into(), demo("local-tool").remove("demo").unwrap())]);
        assert!(matches!(
            inspect(tool, path.clone(), State::default(), external),
            Err(Issue::Changed)
        ));
        assert_eq!(fs::read_to_string(&path)?, original);
    }
    assert_eq!(fs::read_dir(tmp.path())?.count(), 2);
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn native_save_is_scoped_explicit_and_reversible_with_exact_backups() -> anyhow::Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let path = config_path(Tool::Claude, root, true);
    let original = r#"{"account":{"x":12345678901234567890123},"mcpServers":{"other":{"env":{"API_KEY":"foreign-secret"}}}}"#;
    fs::write(&path, original)?;
    let review = preview(Tool::Claude, path.clone(), State::default(), demo("node")).unwrap();
    let backup = review.backup().unwrap().to_owned();
    assert_eq!(fs::read_to_string(&path)?, original);
    assert!(!backup.exists());
    drop(review);
    assert_eq!(fs::read_dir(root)?.count(), 1);

    let review = preview(Tool::Claude, path.clone(), State::default(), demo("node")).unwrap();
    let backup = review.backup().unwrap().to_owned();
    let state = review.apply().unwrap();
    let encoded = serde_json::to_string(&state)?;
    assert!(!encoded.contains("foreign-secret"));
    let state: State = serde_json::from_str(&encoded)?;
    check(Tool::Claude, &path, &state).unwrap();
    assert_eq!(fs::read_to_string(&backup)?, original);
    let actual = fs::read_to_string(&path)?;
    assert!(actual.contains("12345678901234567890123") && actual.contains("foreign-secret"));
    assert!(
        state
            .enabled(Tool::Claude, &root.join("second").join(".claude.json"))
            .is_empty()
    );

    let codex = config_path(Tool::Codex, root, true);
    let review = preview(Tool::Codex, codex.clone(), state, demo("deno")).unwrap();
    assert!(review.backup().is_none() && !codex.exists());
    let state = review.apply().unwrap();
    assert_eq!(state.enabled(Tool::Claude, &path), &demo("node"));
    assert_eq!(state.enabled(Tool::Codex, &codex), &demo("deno"));
    let state = preview(Tool::Claude, path.clone(), state, demo("new"))
        .unwrap()
        .apply()
        .unwrap();
    assert_eq!(state.enabled(Tool::Claude, &path), &demo("new"));
    let state = preview(Tool::Claude, path.clone(), state, Servers::new())
        .unwrap()
        .apply()
        .unwrap();
    assert!(state.enabled(Tool::Claude, &path).is_empty());
    check(Tool::Codex, &codex, &state).unwrap();
    let remaining: serde_json::Value = serde_json::from_slice(&fs::read(&path)?)?;
    assert!(remaining["mcpServers"].get("demo").is_none());
    assert_eq!(
        remaining["mcpServers"]["other"]["env"]["API_KEY"],
        "foreign-secret"
    );
    let state = preview(Tool::Codex, codex, state, Servers::new())
        .unwrap()
        .apply()
        .unwrap();
    assert!(state.is_empty());
    Ok(())
}

#[cfg(any(windows, target_os = "macos"))]
#[test]
fn foreign_edits_after_preview_and_after_apply_never_get_replaced() -> anyhow::Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let path = config_path(Tool::Codex, tmp.path(), true);
    fs::write(&path, "# untouched")?;
    let review = preview(Tool::Codex, path.clone(), State::default(), demo("node")).unwrap();
    let backup = review.backup().unwrap().to_owned();
    fs::write(&path, "# edited")?;
    assert!(matches!(review.apply(), Err(Issue::Changed)));
    assert_eq!(fs::read_to_string(&path)?, "# edited");
    assert!(!backup.exists());
    let state = preview(Tool::Codex, path.clone(), State::default(), demo("node"))
        .unwrap()
        .apply()
        .unwrap();
    let review = preview(Tool::Codex, path.clone(), state.clone(), demo("node")).unwrap();
    assert!(review.backup().is_none());
    let foreign = format!("{}\nenabled = false\n", fs::read_to_string(&path)?);
    fs::write(&path, &foreign)?;
    assert!(matches!(review.apply(), Err(Issue::Changed)));
    assert!(matches!(
        check(Tool::Codex, &path, &state),
        Err(Issue::Changed)
    ));
    assert!(matches!(
        preview(Tool::Codex, path.clone(), state, Servers::new()),
        Err(Issue::Changed)
    ));
    assert_eq!(fs::read_to_string(&path)?, foreign);
    fs::hard_link(&path, tmp.path().join("hardlink"))?;
    assert!(matches!(
        check(Tool::Codex, &path, &State::default()),
        Err(Issue::Unsafe)
    ));
    Ok(())
}

#[cfg(target_os = "macos")]
#[test]
fn native_backup_is_private_and_busy_or_swapped_target_is_preserved() -> anyhow::Result<()> {
    use std::{fs, os::unix::fs::PermissionsExt};
    let tmp = tempfile::tempdir_in("/tmp")?;
    let dir = tmp.path().join("本机: Codex");
    fs::create_dir(&dir)?;
    let path = dir.join("config.toml");
    fs::write(&path, "# keep me")?;
    let review = || preview(Tool::Codex, path.clone(), State::default(), demo("node")).unwrap();
    let locked = review();
    let _file = crate::platform::extensions::open(&path, false, true)?;
    assert!(matches!(locked.apply(), Err(Issue::Busy)));
    drop(_file);
    let pending = review();
    fs::rename(&dir, tmp.path().join("moved"))?;
    fs::create_dir(&dir)?;
    fs::write(&path, "# keep me")?;
    assert!(matches!(pending.apply(), Err(Issue::Changed)));
    assert_eq!(fs::read_dir(&dir)?.count(), 1);
    let ready = review();
    let backup = ready.backup().unwrap().to_owned();
    ready.apply().unwrap();
    assert_eq!(fs::read_to_string(&backup)?, "# keep me");
    assert_eq!(backup.metadata()?.permissions().mode() & 0o077, 0);
    Ok(())
}
