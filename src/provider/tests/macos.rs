use super::*;
use crate::terminal::{Runtime, Session};
use std::{
    env,
    os::unix::fs::PermissionsExt,
    process::Command,
    time::{Duration, Instant},
};

// Re-exec only this test: change the child's PATH, not other test threads or the user's CLI Home.
#[test]
#[ignore = "requires an isolated test Keychain"]
fn saved_providers_reach_unix_pty() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("项目 A");
    let home = tmp.path().join("CLI home");
    let bin = tmp.path().join("tools bin");
    for path in [&project, &bin, &home.join(".codex"), &home.join(".claude")] {
        fs::create_dir_all(path)?;
    }
    let script = r#"#!/bin/sh
set -eu
test "$PWD" -ef "$FIXTURE_PROJECT"
case "${0##*/}:$1" in
codex:--profile)
    test "$3" = --no-alt-screen
    test "$DEMO_API_KEY" = synthetic-fixture
    config="$CODEX_HOME/$2.config.toml"
    /usr/bin/grep -q '127.0.0.1:40001/v1' "$config"
    shift 3
    ;;
claude:--settings)
    test "$ANTHROPIC_API_KEY" = synthetic-fixture
    test "$ANTHROPIC_MODEL" = mapped-v1
    test -d "$CLAUDE_CONFIG_DIR"
    config="$2"
    shift 2
    ;;
*) exit 42 ;;
esac
test "$#" = 2
test "$1" = --tag
test "$2" = '中 & $HOME 50%'
/usr/bin/grep -q mapped-v1 "$config"
if /usr/bin/grep -q synthetic-fixture "$config"; then exit 43; fi
printf '%s' "$config" > "$FIXTURE_PROJECT/consumed"
"#;
    for cli in ["codex", "claude"] {
        let exe = bin.join(cli);
        fs::write(&exe, script)?;
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
    }
    let status = Command::new(env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "provider::tests::macos::fixture_child",
        ])
        .env(
            "PATH",
            env::join_paths([
                bin.as_path(),
                std::path::Path::new("/usr/bin"),
                std::path::Path::new("/bin"),
            ])?,
        )
        .env("CLI_MANAGER_HOME", tmp.path().join("workspace"))
        .env("FIXTURE_PROJECT", &project)
        .env("FIXTURE_HOME", &home)
        .status()?;
    assert!(status.success(), "provider fixture child failed: {status}");
    assert!(project.join("completed").is_file());
    Ok(())
}

#[test]
#[ignore = "invoked by saved_providers_reach_unix_pty only"]
fn fixture_child() -> anyhow::Result<()> {
    let project = std::path::PathBuf::from(env::var_os("FIXTURE_PROJECT").unwrap());
    let home = std::path::PathBuf::from(env::var_os("FIXTURE_HOME").unwrap());
    for tool in [Tool::Codex, Tool::Claude] {
        let mut prefs = Settings::default();
        let id = prefs.select(project.clone());
        let mut item = record(tool);
        if tool == Tool::Codex {
            item.managed.as_mut().unwrap().document =
                "[model_providers.team]\nenv_key='DEMO_API_KEY'".into();
        }
        assert!(
            prefs
                .put_managed(item, String::new(), KeyChange::Replace("synthetic-fixture"))
                .unwrap()
        );
        assert!(prefs.bind(id, tool, Some(prefs.providers[0].id)));
        let file = home.join("workspace.json");
        prefs.save(&file)?;
        let prefs = Settings::load(&file)?;
        let source = prefs.provider(prefs.project(id).unwrap(), tool).unwrap();
        let runtime = Runtime {
            wsl: false,
            lang: Language::English,
            cmd_init: false,
            agent_key: None,
            home: Some(home.clone()),
            custom_shell: None,
            connections: Default::default(),
            history: 1000,
            status: None,
        };
        let (session, _notices) = Session::spawn_project(
            &project,
            tool,
            Some(LaunchProvider::capture(source, &prefs)),
            "--tag '中 & $HOME 50%'",
            "",
            runtime,
        )?;
        let deadline = Instant::now() + Duration::from_secs(10);
        while !session.done() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(session.code(), Some(0), "{} PTY fixture", tool.label());
        let path = fs::read_to_string(project.join("consumed"))?;
        // Event::Exit may precede the cleanup thread joining the PTY reader.
        while tool == Tool::Claude
            && std::path::Path::new(&path).exists()
            && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(std::path::Path::new(&path).exists(), tool == Tool::Codex);
        fs::remove_file(project.join("consumed"))?;
    }
    assert!(!home.join(".codex/config.toml").exists());
    fs::write(project.join("completed"), "ok")?;
    Ok(())
}
