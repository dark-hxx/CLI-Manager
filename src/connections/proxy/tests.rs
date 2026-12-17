use super::*;

const LANG: Language = Language::English;
const GLOBAL: &str = "http://127.0.0.1:9000";

fn legacy() -> Connections {
    serde_json::from_str(r#"{"global":{"Custom":{"url":"http://127.0.0.1:9000","bypass":"localhost"}},"cli":{"codex":"Direct"}}"#).unwrap()
}

fn environment(settings: &Connections, tool: Tool) -> HashMap<String, String> {
    let mut env = HashMap::new();
    settings.apply(tool, &mut env, LANG).unwrap();
    env
}

#[test]
fn old_workspace_defaults_to_enabled_and_can_disable_without_losing_rules() {
    let mut settings = legacy();
    assert!(settings.valid() && settings.global_enabled());
    for tool in [Tool::Claude, Tool::Cmd, Tool::Wsl] {
        let env = environment(&settings, tool);
        for key in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
            assert_eq!(env[key], GLOBAL);
        }
        assert_eq!(env["NO_PROXY"], "localhost,127.0.0.1,::1");
    }
    assert!(environment(&settings, Tool::Ssh).is_empty());
    assert!(environment(&settings, Tool::CustomShell(1)).is_empty());
    let direct = environment(&settings, Tool::Codex);
    assert_eq!(direct["HTTP_PROXY"], "");
    assert_eq!(direct["NO_PROXY"], "");
    settings.set_global(false, settings.rule(None).clone());
    let mut loaded: Connections =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert!(!loaded.global_enabled());
    assert_eq!(loaded.rule(None).full_url(LANG).unwrap().as_str(), GLOBAL);
    assert!(environment(&loaded, Tool::Claude).is_empty());
    assert_eq!(environment(&loaded, Tool::Codex)["HTTP_PROXY"], "");
    loaded.set_agent(Tool::Codex, Proxy::Inherit);
    loaded.set_global(true, loaded.rule(None).clone());
    assert_eq!(environment(&loaded, Tool::Codex)["HTTP_PROXY"], GLOBAL);
}

#[test]
fn launch_matches_command_positions_and_respects_project_mode() {
    let mut settings = legacy();
    let agent = "socks5h://[::1]:1080";
    settings.set_agent(Tool::DeepSeek, Proxy::custom(agent, "", LANG).unwrap());
    assert!(settings.valid() && settings.cli.contains_key("deepseek-harness"));
    for command in [
        "dsh-tui -v",
        "dsh --profile dsh-tui",
        "dst.exe",
        "deepseek-harness",
        r#"cd test && "C:\test space\dsh-tui.CMD" --help"#,
    ] {
        let selected = settings.for_launch(ProjectProxy::Follow, Some(command));
        assert_eq!(environment(&selected, Tool::Cmd)["HTTP_PROXY"], agent);
    }
    for command in [
        None,
        Some("echo codex"),
        Some("codex-custom -v"),
        Some(r#"echo "x & codex --help""#),
    ] {
        let selected = settings.for_launch(ProjectProxy::Follow, command);
        assert_eq!(environment(&selected, Tool::Cmd)["HTTP_PROXY"], GLOBAL);
    }
    let run = |mode| {
        environment(
            &settings.for_launch(mode, Some("codex --help")),
            Tool::PowerShell,
        )
    };
    assert!(run(ProjectProxy::System).is_empty());
    assert_eq!(run(ProjectProxy::Global)["HTTP_PROXY"], GLOBAL);
    assert_eq!(run(ProjectProxy::Follow)["HTTP_PROXY"], "");
    assert_eq!(run(ProjectProxy::Direct)["NO_PROXY"], "");
}

#[test]
fn explicit_project_variables_win_case_insensitively() {
    let settings = legacy();
    let mut env = HashMap::from([("https_proxy".into(), "http://localhost:1080".into())]);
    settings.apply(Tool::Codex, &mut env, LANG).unwrap();
    assert_eq!(env["NO_PROXY"], "");
    assert_eq!(env["https_proxy"], "http://localhost:1080");
    assert!(!env.contains_key("HTTPS_PROXY"));
    env.insert("HTTPS_PROXY".into(), "duplicate".into());
    assert!(settings.apply(Tool::Claude, &mut env, LANG).is_err());
    assert_eq!(
        merge_no_proxy(" LOCALhost,::1; *.internal 10.0.0.0/8,*.INTERNAL"),
        "localhost,127.0.0.1,::1,*.internal,10.0.0.0/8"
    );
}

#[test]
fn only_supported_authorities_are_valid_and_persisted_urls_must_be_public() {
    for raw in [
        "https://proxy.invalid",
        "http://127.0.0.1:8000",
        "socks5://localhost:1080",
        "SOCKS5H://localhost",
        "http://[::1]:8000/",
        "socks5h://[::1]:1080",
        "http://user%40team:pa%20ss@localhost:8080",
    ] {
        assert!(validate_proxy(raw, "", LANG).is_ok(), "{raw}");
    }
    for raw in [
        "http://@localhost",
        "socks5://:@localhost",
        "http://user%0A:p@localhost",
        "http://a:%ZZ@host",
        "http://user:a@b@host",
        "http://example.invalid:0",
        "socks5://localhost:65536",
        "http://proxy.invalid/a",
        "http://proxy.invalid/?q",
        "https://proxy.invalid#part",
        "file:///a",
        "http://bad\nname",
        "http://localhost:/",
    ] {
        assert!(validate_proxy(raw, "", LANG).is_err(), "{raw}");
    }
    assert!(validate_proxy(GLOBAL, "http://user@host", LANG).is_err());
    let mut settings = legacy();
    let Proxy::Custom { url, .. } = &mut settings.global else {
        unreachable!()
    };
    *url = "http://user:example@localhost:3128".into();
    assert!(!settings.valid());
    assert!(
        settings
            .apply(Tool::Cmd, &mut HashMap::new(), LANG)
            .is_err()
    );
}

#[test]
#[cfg(windows)]
fn encrypted_credentials_roundtrip_and_cannot_be_redirected() {
    let raw = "socks5h://user%40team:fake%3Apassword@127.0.0.1:1080";
    let mut settings = legacy();
    settings.set_global(true, Proxy::custom(raw, "", LANG).unwrap());
    let json = serde_json::to_string(&settings).unwrap();
    assert!(json.contains("socks5h://127.0.0.1:1080"));
    assert!(!json.contains("team") && !json.contains("password"));
    let restored: Connections = serde_json::from_str(&json).unwrap();
    assert!(restored.valid());
    assert_eq!(environment(&restored, Tool::Claude)["ALL_PROXY"], raw);
    let redirected: Connections =
        serde_json::from_str(&json.replace("127.0.0.1", "proxy.invalid")).unwrap();
    let mut env = HashMap::new();
    let error = redirected.apply(Tool::Cmd, &mut env, LANG).unwrap_err();
    assert!(env.is_empty() && !error.to_string().contains("password"));
    let Proxy::Custom { auth, .. } = &mut settings.global else {
        unreachable!()
    };
    auth[0] ^= 1;
    assert!(settings.apply(Tool::Cmd, &mut env, LANG).is_err());
    assert!(env.is_empty());
}
