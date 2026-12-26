use super::*;
const EXE: &str = "/Applications/CLI-Manager.app/Contents/MacOS/cli-manager";
const ALL: Selection = Selection {
    remove: false,
    module: None,
};

#[test]
fn original_kimi_grok_and_agy_upgrade_in_place_and_uninstall_only_owned_commands() {
    let kimi = format!(
        r#"[[hooks]]
event="TurnStarted"
command="'{EXE}' __hook --source kimi --event UserPromptSubmit --owner cli-manager-local"
timeout=5
[[hooks]]
event="Stop"
command="'{EXE}' __hook --source kimi --event Stop --owner cli-manager-ssh-agent:elsewhere"
timeout=5
"#
    );
    let grok=json!({"hooks":{"Stop":[{"matcher":"","hooks":[{"type":"command","command":format!("'{EXE}' __hook --source grok --event Stop"),"timeout":15}]}]}}).to_string();
    let agy=json!({"other":{"test":"unchanged"},"cli-manager-antigravity":{"Stop":[{"type":"command","command":format!("'{EXE}' __hook --source antigravity --event Stop"),"timeout":10}]}}).to_string();
    for (tool, original, keep) in [
        (Tool::Kimi, kimi, "cli-manager-ssh-agent:elsewhere"),
        (Tool::Grok, grok, ""),
        (Tool::Agy, agy, "unchanged"),
    ] {
        let run = |raw: &[u8], remove| {
            plan(
                tool,
                raw,
                EXE,
                Selection {
                    remove,
                    module: None,
                },
            )
            .unwrap()
        };
        let next = run(original.as_bytes(), false);
        assert!(next.renamed);
        let text = std::str::from_utf8(&next.after).unwrap();
        assert!(text.contains(keep) && text.contains("--subagent-hook"));
        assert!(!text.contains("--owner cli-manager-local"));
        let verified = run(&next.after, false);
        assert_eq!(verified.summary(), S::Installed);
        assert_eq!(verified.after, next.after);
        for bytes in [original.as_bytes(), &next.after] {
            let removed = run(bytes, true);
            assert!(std::str::from_utf8(&removed.after).unwrap().contains(keep));
            assert_eq!(run(&removed.after, false).summary(), S::Absent);
        }
        let modified = original.replacen("__hook", "unrelated __hook", 1);
        assert!(plan(tool, modified.as_bytes(), EXE, ALL).is_none());
    }
}

#[test]
fn pi_full_template_required_and_module_mask_survives_partial_updates() {
    let prior =
        include_str!("../pi_legacy.ts").replace("__BINARY__", &serde_json::to_string(EXE).unwrap());
    let updated = plan(
        Tool::Pi,
        prior.as_bytes(),
        EXE,
        Selection {
            module: Some(M::Start),
            remove: true,
        },
    )
    .unwrap();
    assert!(updated.renamed);
    let inspect = plan(Tool::Pi, &updated.after, EXE, ALL).unwrap();
    assert_eq!(
        inspect.items,
        vec![
            (M::Start, S::Absent),
            (M::Running, S::Installed),
            (M::Stop, S::Installed)
        ]
    );
    let modified = format!("{prior}\n// user extension");
    assert!(plan(Tool::Pi, modified.as_bytes(), EXE, ALL).is_none());
    assert!(
        plan(
            Tool::Pi,
            b"// __CLI_MANAGER_PI_HOOK__\n// CLI_MANAGER_MODULE:stop\n",
            EXE,
            ALL
        )
        .is_none()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn missing_app_is_repairable_but_another_installation_is_not() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let old = root
        .path()
        .join("旧 app's/CLI-Manager.app/Contents/MacOS/cli-manager");
    let exe = old.to_str().unwrap();
    for tool in super::super::EXTRA {
        let original = plan(tool, b"", exe, ALL).unwrap();
        let next = plan(tool, &original.after, EXE, ALL).unwrap();
        assert!(next.renamed);
        assert_eq!(
            plan(tool, &next.after, EXE, ALL).unwrap().summary(),
            S::Installed
        );
        std::fs::create_dir_all(old.parent().unwrap())?;
        std::fs::write(&old, b"another installation")?;
        assert!(plan(tool, &original.after, EXE, ALL).is_none());
        std::fs::remove_file(&old)?;
    }
    Ok(())
}

#[test]
fn original_agy_wsl_registration_requires_the_selected_distribution() {
    let cmd = "'/mnt/c/cli-manager.exe' __hook --source antigravity --event Stop --agy-wsl-distro 'Ubuntu'";
    let data =
        json!({"cli-manager-antigravity":{"Stop":[{"type":"command","command":cmd,"timeout":10}]}})
            .to_string();
    let inspect = |distro| {
        plan_for(
            Tool::Agy,
            data.as_bytes(),
            "/mnt/c/cli-manager.exe",
            ALL,
            distro,
            false,
        )
    };
    assert!(inspect(Some("Ubuntu")).unwrap().renamed);
    assert!(inspect(None).is_none() && inspect(Some("Debian")).is_none());
}
