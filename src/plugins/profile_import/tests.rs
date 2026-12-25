use super::*;
use crate::{
    model::Provider,
    provider::{ProviderKey, platform::protect},
};
use serde_json::json;

fn sample(tool: Tool) -> Result<Import> {
    let mut managed = Managed::new(tool);
    managed.base_url = "https://api.example.invalid".into();
    managed.model = "qa-model".into();
    managed.body = match tool {
        Tool::Codex => json!({"reasoning":{"effort":"high"}}),
        Tool::Claude => json!({"thinking":{"budget_tokens":4096}}),
        _ => unreachable!(),
    }
    .to_string();
    let envelope = format!("{}\n{}\nsecret-fixture", tool.command(), managed.base_url);
    managed.keys.push(ProviderKey::first(protect(&envelope)?));
    let mut settings = Settings::default();
    settings.projects = vec![serde_json::from_value(
        json!({"id":19,"name":"Demo","path":".","codex":20,"claude":20}),
    )?];
    settings.providers = vec![Provider {
        id: 20,
        tool,
        name: "QA".into(),
        target: String::new(),
        managed: Some(managed),
    }];
    assert!(Import::capture(&settings, 22, tool).is_err());
    Import::capture(&settings, 19, tool)
}

#[test]
fn projects_one_active_key_without_credentials_in_arguments() -> Result<()> {
    for tool in [Tool::Claude, Tool::Codex] {
        let mut import = sample(tool)?;
        assert_eq!(import.provider_id(), 20);
        let payload: Value = serde_json::from_slice(&import.body()?)?;
        assert_eq!(payload["model"], "qa-model");
        assert!(!payload["args"].to_string().contains("secret-fixture"));
        assert_eq!(
            payload["env"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|v| v["value"] == "secret-fixture")
                .count(),
            1
        );
        if tool == Tool::Codex {
            assert!(
                payload["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|arg| arg == "model_reasoning_effort=\"high\"")
            );
            assert!(
                payload["args"]
                    .to_string()
                    .contains("https://api.example.invalid/v1")
            );
            assert!(
                payload["args"]
                    .to_string()
                    .contains("requires_openai_auth=false")
            );
        } else {
            assert!(
                payload["env"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["name"] == "MAX_THINKING_TOKENS" && v["value"] == "4096")
            );
            assert!(
                payload["env"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v["name"] == "ANTHROPIC_API_KEY" && v["value"] == "secret-fixture")
            );
        }
        import.managed.base_url = "https://changed.invalid".into();
        assert!(import.body().is_err());
    }
    Ok(())
}

#[test]
fn non_core_listener_receives_no_bytes() -> Result<()> {
    assert!(approved("other.service").is_none());
    let target = approved("fardock.tap-code").unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let root = tempfile::tempdir()?;
    let request = json!({"base":format!("http://{}",listener.local_addr()?),"backendId":"not-core","token":"not-sent"});
    assert!(
        sample(Tool::Claude)?
            .execute_at(request, root.path(), target)
            .is_err()
    );
    let (mut socket, _) = listener.accept()?;
    use std::io::Read;
    assert_eq!(socket.read(&mut [0u8; 1])?, 0);
    Ok(())
}

#[test]
#[ignore = "requires TAP_CODE_TEST_EXE (pre-0.0.4)"]
fn official_core_accepts_isolated_profiles() -> Result<()> {
    let target = approved("fardock.tap-code").unwrap();
    use std::{
        fs,
        os::windows::process::CommandExt,
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };
    struct Fixture(Child);
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let image = root.join("releases/pre-0.0.4/tap-code-server.exe");
    let data = root.join("data");
    fs::create_dir_all(image.parent().unwrap())?;
    fs::create_dir(&data)?;
    fs::copy(std::env::var("TAP_CODE_TEST_EXE")?, &image)?;
    use sha2::{Digest, Sha256};
    assert_eq!(
        format!("{:x}", Sha256::digest(fs::read(&image)?)),
        target.sha256
    );
    fs::write(
        root.join(".tap-code-managed"),
        json!({"managedBy":"tap-code","instance":"tap-code","installDir":root}).to_string(),
    )?;
    fs::write(root.join("current.txt"), "pre-0.0.4\r\n")?;
    let command = || {
        let mut cmd = Command::new(&image);
        let windows = std::env::var_os("SystemRoot").unwrap();
        cmd.env_clear()
            .env("SystemRoot", &windows)
            .env("WINDIR", &windows)
            .env("PATH", Path::new(&windows).join("System32"))
            .envs(
                [
                    "USERPROFILE",
                    "APPDATA",
                    "LOCALAPPDATA",
                    "HOME",
                    "TEMP",
                    "TMP",
                ]
                .map(|name| (name, root)),
            )
            .current_dir(root)
            .arg("--data-dir")
            .arg(&data)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x08000000);
        cmd
    };
    let token = command()
        .args(["token", "create", "--days", "1", "--label", "QA", "--plain"])
        .stdout(Stdio::piped())
        .output()?;
    ensure!(token.status.success(), "fixture token");
    let token = String::from_utf8(token.stdout)?;
    let address = std::net::TcpListener::bind("127.0.0.1:0")?.local_addr()?;
    let proc = Fixture(
        command()
            .args(["serve", "--listen", &address.to_string()])
            .spawn()?,
    );
    fs::write(
        data.join("server.pid"),
        json!({"pid":proc.0.id(),"exe":image}).to_string(),
    )?;
    let until = Instant::now() + Duration::from_secs(10);
    let base = format!("http://{address}");
    let mut socket = loop {
        match local::connect(&base, root, target) {
            Ok(s) => break s,
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(120)),
            Err(e) => return Err(e),
        }
    };
    let info = local::request(&mut socket, token.trim(), "/api/v1/info", None)?;
    let extra =
        json!({"base":base,"token":token.trim(),"backendId":info["backendId"],"path":"/override"});
    assert!(
        sample(Tool::Codex)?
            .execute_at(extra, root, target)
            .is_err()
    );
    fs::write(root.join("current.txt"), "unreviewed")?;
    assert!(local::connect(&base, root, target).is_err());
    fs::write(root.join("current.txt"), "pre-0.0.4\r\n")?;
    for tool in [Tool::Codex, Tool::Claude] {
        let stale = json!({"base":base,"token":token.trim(),"backendId":"old-backend"});
        assert!(sample(tool)?.execute_at(stale, root, target).is_err());
        let request = json!({"base":base,"token":token.trim(),"backendId":info["backendId"]});
        let id = sample(tool)?.execute_at(request.clone(), root, target)?;
        assert!(!id.is_empty());
        assert!(sample(tool)?.execute_at(request, root, target).is_err());
        let mut socket = local::connect(&base, root, target)?;
        let fresh = local::request(&mut socket, token.trim(), "/api/v1/info", None)?;
        let agent = fresh["agents"]
            .as_array()
            .and_then(|agents| agents.iter().find(|a| a["id"] == tool.command()))
            .context("Missing fixture agent")?;
        let profiles = agent["profiles"].as_array().context("Missing profiles")?;
        assert_eq!(
            profiles
                .iter()
                .filter(|p| p["name"] == "FarDock · QA")
                .count(),
            1
        );
        assert!(
            profiles
                .iter()
                .any(|p| p["id"] == id && p["name"] == "FarDock · QA")
        );
        assert!(
            !fresh.to_string().contains("secret-fixture"),
            "Core info discloses profile credentials"
        );
    }
    Ok(())
}
