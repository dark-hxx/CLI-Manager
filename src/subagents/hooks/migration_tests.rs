use super::*;

const MAC: &str = "/Applications/CLI-Manager.app/Contents/MacOS/cli-manager";

fn inspect(doc: &Value, module: Option<M>) -> Result<Analysis, Issue> {
    analyze(
        Tool::Codex,
        Path::new(MAC),
        Path::new("/test/hooks.json"),
        &serde_json::to_vec(doc).unwrap(),
        &toml::Table::new(),
        module,
        false,
    )
}

fn original(exe: &str, event: &str, matcher: &str) -> Value {
    let command = format!("'{exe}' __hook --source codex --event {event}");
    json!({"matcher":matcher,"hooks":[{"type":"command","command":command,"timeout":15}]})
}

#[test]
fn original_codex_commands_upgrade_in_place_including_both_tool_callbacks() {
    let mut doc = json!({"hooks":{}});
    let other = json!({"hooks":[{"type":"command","command":"other __hook --event Stop"}]});
    for (event, callback, matcher) in [
        ("SessionStart", "SessionStart", ""),
        ("UserPromptSubmit", "UserPromptSubmit", ""),
        ("PermissionRequest", "PermissionRequest", ""),
        ("Stop", "Stop", ""),
        ("SubagentStart", "SubagentStart", ""),
        ("SubagentStop", "SubagentStop", ""),
        ("PostToolUse", "ToolStop", ""),
    ] {
        doc["hooks"][event] = json!([other, original(MAC, callback, matcher)]);
    }
    doc["hooks"]["PreToolUse"] = json!([
        original(MAC, "Notification", "^request_user_input(_async)?$"),
        other,
        original(MAC, "ToolStart", "")
    ]);
    let partial = inspect(&doc, Some(M::Attention)).unwrap();
    assert!(partial.renamed && !partial.trusted);
    let staged: Value = serde_json::from_slice(&partial.after).unwrap();
    assert_eq!(staged["hooks"]["Stop"], doc["hooks"]["Stop"]);
    assert_eq!(
        staged["hooks"]["PreToolUse"][2],
        doc["hooks"]["PreToolUse"][2]
    );
    let all = inspect(&staged, None).unwrap();
    let done: Value = serde_json::from_slice(&all.after).unwrap();
    assert_eq!(done["hooks"]["PreToolUse"][1], other);
    assert_eq!(done["hooks"]["PreToolUse"].as_array().unwrap().len(), 3);
    assert_eq!(done["hooks"]["Stop"][0], other);
    assert!(!done.to_string().contains("__hook --source codex"));
    for list in done["hooks"].as_object().unwrap().values() {
        for group in list.as_array().unwrap().iter().filter(|v| **v != other) {
            assert_eq!(
                group["hooks"][0]["command"],
                format!("'{MAC}' --subagent-hook codex")
            );
            assert_eq!(group["hooks"][0]["timeout"], 15);
        }
    }
    let next = inspect(&done, None).unwrap();
    assert!(!next.renamed && !next.trusted);
    assert_eq!(next.after, all.after);
}

#[test]
fn codex_five_second_template_can_be_repaired() {
    let old = json!({"hooks":[{"type":"command","command":format!("'{MAC}' --subagent-hook codex"),"timeout":5}]});
    let doc = json!({"hooks":{"Stop":[old]}});
    let result = inspect(&doc, Some(M::Stop)).unwrap();
    assert!(result.renamed && result.items.contains(&(M::Stop, S::Partial)));
    let after: Value = serde_json::from_slice(&result.after).unwrap();
    assert_eq!(after["hooks"]["Stop"][0]["hooks"][0]["timeout"], 15);
    assert_eq!(
        after["hooks"]["Stop"][0]["hooks"][0]["command"],
        format!("'{MAC}' --subagent-hook codex")
    );
}

#[test]
fn only_exact_templates_are_upgraded_and_duplicates_collapse() {
    let other = original(
        "/Applications/Another.app/Contents/MacOS/cli-manager",
        "Stop",
        "",
    );
    let wrong = original(MAC, "ToolStop", "");
    let custom = original(MAC, "Stop", "private");
    let current = group(Path::new(MAC), " codex").unwrap();
    let doc = json!({"hooks":{"Stop":[other,wrong,custom,current,original(MAC,"Stop","")]}});
    let result = inspect(&doc, Some(M::Stop)).unwrap();
    let after: Value = serde_json::from_slice(&result.after).unwrap();
    assert_eq!(
        after["hooks"]["Stop"],
        json!([other, wrong, custom, current])
    );
    let mut edited = current.clone();
    edited["hooks"][0]["timeout"] = json!(7);
    assert!(matches!(
        inspect(&json!({"hooks":{"Stop":[edited]}}), None),
        Err(Issue::Changed)
    ));
    let mut mixed = current.clone();
    mixed["hooks"]
        .as_array_mut()
        .unwrap()
        .push(json!({"command":"custom"}));
    assert!(matches!(
        inspect(&json!({"hooks":{"Stop":[mixed]}}), None),
        Err(Issue::Changed)
    ));
}

#[test]
fn disk_images_and_translocation_are_not_stable_install_targets() {
    for prefix in [
        "/Volumes/CLI-Manager",
        "/Volumes/CLI-Manager 2",
        "/private/var/folders/abc/AppTranslocation/uuid/d",
    ] {
        assert!(legacy::transient(Path::new(&format!(
            "{prefix}/CLI-Manager.app/Contents/MacOS/cli-manager"
        ))));
    }
    assert!(!legacy::transient(Path::new(MAC)));
    assert!(!legacy::transient(Path::new(
        "/Volumes/Projects/CLI-Manager.app/Contents/MacOS/cli-manager"
    )));
}

#[cfg(target_os = "macos")]
#[test]
fn relocation_requires_a_missing_bundle_and_never_follows_links() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().join("旧 app's $USER");
    let path = folder.join("CLI-Manager.app/Contents/MacOS/cli-manager");
    let current = group(&path, " codex").unwrap();
    let quoted = path.to_str().unwrap().replace('\'', "'\\''");
    for mut old in [current.clone(), original(&quoted, "Stop", "")] {
        if old == current {
            old["hooks"][0]["timeout"] = json!(5);
        }
        let doc = json!({"hooks":{"Stop":[old]}});
        let repair = inspect(&doc, Some(M::Stop)).unwrap();
        assert!(repair.renamed);
        let result: Value = serde_json::from_slice(&repair.after).unwrap();
        assert_eq!(
            result["hooks"]["Stop"][0],
            group(Path::new(MAC), " codex").unwrap()
        );
    }
    let doc = json!({"hooks":{"Stop":[current]}});
    std::os::unix::fs::symlink(temp.path(), &folder).unwrap();
    assert!(matches!(inspect(&doc, None), Err(Issue::Changed)));
    std::fs::remove_file(&folder).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"another install").unwrap();
    assert!(matches!(inspect(&doc, None), Err(Issue::Changed)));
}

#[test]
fn original_claude_and_five_second_callbacks_upgrade_without_claiming_foreign_groups() {
    let mut settings = json!({"hooks":{},"env":{"extra":7}});
    for &(event, matcher, callback) in legacy::CLAUDE {
        let cmd = format!("'{MAC}' __hook --source claude --event {callback}");
        let group =
            json!({"matcher":matcher,"hooks":[{"type":"command","command":cmd,"timeout":15}]});
        settings["hooks"]
            .as_object_mut()
            .unwrap()
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap()
            .push(group);
    }
    let foreign = json!({"hooks":[{"command":"another --source claude","type":"command"}]});
    settings["hooks"]["Stop"]
        .as_array_mut()
        .unwrap()
        .push(foreign.clone());
    let check = |input: &Value, only, remove| {
        analyze(
            Tool::Claude,
            Path::new(MAC),
            Path::new("settings.json"),
            &serde_json::to_vec(input).unwrap(),
            &toml::Table::new(),
            only,
            remove,
        )
        .unwrap()
    };
    let partial = check(&settings, Some(M::Subagent), false);
    let doc: Value = serde_json::from_slice(&partial.after).unwrap();
    assert_eq!(doc["hooks"]["Stop"], settings["hooks"]["Stop"]);
    assert_eq!(
        doc["hooks"]["PreToolUse"][0],
        settings["hooks"]["PreToolUse"][0]
    );
    assert_eq!(doc["hooks"]["PreToolUse"][1]["matcher"], "Agent|Task");
    let migrated = check(&doc, None, false);
    assert!(migrated.renamed);
    let doc: Value = serde_json::from_slice(&migrated.after).unwrap();
    assert!(!doc.to_string().contains("__hook"));
    assert_eq!(doc["hooks"]["Stop"][0]["hooks"][0]["timeout"], 15);
    assert_eq!(doc["hooks"]["PreToolUse"].as_array().unwrap().len(), 3);
    assert_eq!(check(&doc, None, false).after, migrated.after);
    for before in [&settings, &doc] {
        let removed = check(before, None, true);
        assert_eq!(
            serde_json::from_slice::<Value>(&removed.after).unwrap(),
            json!({"hooks":{"Stop":[foreign]},"env":{"extra":7}})
        );
    }
    let old = json!({"hooks":[{"type":"command","command":format!("'{MAC}' --subagent-hook claude"),"timeout":5}]});
    let old = json!({"hooks":{"PreToolUse":[old],"PostToolUse":[old],"Stop":[old]}});
    let next = check(&old, None, false);
    assert!(next.renamed);
    assert_eq!(
        check(&serde_json::from_slice(&next.after).unwrap(), None, false).after,
        next.after
    );
}

#[cfg(windows)]
#[test]
fn wsl_and_claude_relocate_missing_cli_manager_and_offer_takeover_for_other_install() {
    crate::wsl::mounts::fixture();
    let temp = tempfile::tempdir().unwrap();
    let missing_cli_mgr = temp.path().join("Old Install").join("cli-manager.exe");
    let wsl_old = crate::wsl::drive_to_linux(&missing_cli_mgr).unwrap();
    let wsl_current = "/mnt/z/Current/cli-manager.exe";
    let existing_other = temp.path().join("Other Install").join("cli-manager.exe");
    std::fs::create_dir_all(existing_other.parent().unwrap()).unwrap();
    std::fs::write(&existing_other, b"installed").unwrap();
    let wsl_other = crate::wsl::drive_to_linux(&existing_other).unwrap();

    for tool in [Tool::Codex, Tool::Claude] {
        let mut old_doc = json!({"hooks":{}});
        let defs = if tool == Tool::Claude {
            legacy::CLAUDE
        } else {
            legacy::CALLBACKS
        };
        for &(event, matcher, callback) in defs {
            let cmd = legacy::original_command(&wsl_old, tool.command(), callback);
            let group =
                json!({"matcher":matcher,"hooks":[{"type":"command","command":cmd,"timeout":15}]});
            old_doc["hooks"]
                .as_object_mut()
                .unwrap()
                .entry(event)
                .or_insert_with(|| json!([]))
                .as_array_mut()
                .unwrap()
                .push(group);
        }
        let raw = serde_json::to_vec(&old_doc).unwrap();
        let relocated = analyze(
            tool,
            Path::new(wsl_current),
            Path::new("/home/u/.config/hooks.json"),
            &raw,
            &toml::Table::new(),
            None,
            false,
        )
        .unwrap();
        assert!(relocated.renamed);
        assert!(relocated.others.is_empty());

        let conflict_doc =
            analyze(tool, Path::new(&wsl_other), Path::new("/home/u/.config/hooks.json"), b"{}", &toml::Table::new(), None, false)
                .unwrap();
        assert!(matches!(
            analyze(
                tool,
                Path::new(wsl_current),
                Path::new("/home/u/.config/hooks.json"),
                &conflict_doc.after,
                &toml::Table::new(),
                None,
                false,
            ),
            Err(Issue::Changed)
        ));
        let taken = analyze_with_takeover(
            tool,
            Path::new(wsl_current),
            Path::new("/home/u/.config/hooks.json"),
            &conflict_doc.after,
            &toml::Table::new(),
            None,
            false,
            true,
        )
        .unwrap();
        assert!(taken.renamed);
        assert_eq!(taken.others, vec![wsl_other.clone()]);
    }
}
