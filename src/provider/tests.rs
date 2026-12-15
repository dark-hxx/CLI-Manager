use super::*;
use std::{collections::HashMap, fs};

fn record(tool: Tool) -> Provider {
    Provider {
        id: 0,
        tool,
        name: "Example".into(),
        target: String::new(),
        managed: Some(Managed {
            model: "source".into(),
            base_url: "http://127.0.0.1:40001/v1".into(),
            mapping: r#"{"source":"mapped-v1"}"#.into(),
            ..Managed::new(tool)
        }),
    }
}

#[test]
fn managed_codex_defaults_to_cli_manager_identity_and_projects_the_selected_table() {
    let mut item = record(Tool::Codex);
    let prefs = Settings::default();
    let default: toml::Table = toml::from_str(&item.preview(&prefs).unwrap()).unwrap();
    assert_eq!(default["model_provider"].as_str(), Some("custom"));
    assert_eq!(
        default["model_providers"]["custom"]["name"].as_str(),
        Some("custom")
    );

    let m = item.managed.as_mut().unwrap();
    m.document = r#"
        model_provider = "team-a_2"
        model = "from-doc"
        model_context_window = 272000
        model_auto_compact_token_limit = 272000
        model_reasoning_effort = "xhigh"
        service_tier = "default"
        personality = "pragmatic"
        approvals_reviewer = "user"
        [model_providers.team-a_2]
        name = "Team"
        env_key = "TEAM_API_KEY"
        base_url = "http://127.0.0.1:40001/v1"
        model_catalog_url = "http://127.0.0.1:40001/v1/models"
        wire_api = "responses"
        requires_openai_auth = true
        [features]
        api_key_model_discovery = true
        enable_request_compression = true
        fast_mode = true
    "#
    .into();
    let common = "model_reasoning_effort='low'\n[features]\nfast_mode=false";
    let cfg = m
        .effective(Tool::Codex, item.id, common, prefs.lang)
        .unwrap();
    let preview: toml::Table = toml::from_str(&cfg.preview().unwrap()).unwrap();
    let args = launch::codex_args(&cfg.root).unwrap();
    let cli: toml::Table = toml::from_str(
        &args
            .as_chunks::<2>()
            .0
            .iter()
            .map(|a| a[1].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    assert_eq!(preview, cli);
    assert_eq!(cli["model_provider"].as_str(), Some("team-a_2"));
    assert_eq!(cli["model_providers"].as_table().unwrap().len(), 1);
    assert_eq!(cli["model"].as_str(), Some("mapped-v1"));
    assert_eq!(cli["model_reasoning_effort"].as_str(), Some("xhigh"));
    assert_eq!(cli["features"]["fast_mode"].as_bool(), Some(true));
    assert!(
        args.iter()
            .any(|s| s == "features.api_key_model_discovery=true")
    );
    let table = &cli["model_providers"]["team-a_2"];
    assert_eq!(table["name"].as_str(), Some("Team"));
    assert_eq!(table["requires_openai_auth"].as_bool(), Some(false));
    assert_eq!(table["env_key"].as_str(), Some("TEAM_API_KEY"));
    assert_eq!(
        table["model_catalog_url"].as_str(),
        Some("http://127.0.0.1:40001/v1/models")
    );
    let projected = item.preview_layer(&prefs, Layer::Effective).unwrap();
    assert_eq!(projected.text, item.preview(&prefs).unwrap());
    assert_eq!(
        projected.fields[1],
        ("model_provider", "team-a_2".into(), "供应商配置")
    );
    assert_eq!(
        projected.fields[2],
        ("请求模型", "mapped-v1".into(), "模型映射")
    );
}

#[test]
fn common_config_validation_does_not_overflow_on_an_invalid_catalog_sequence() {
    let raw =
        serde_json::json!({"version":8,"sequence":u64::MAX,"codex_common":"model_provider='demo'"});
    assert!(Settings::from_bytes(&serde_json::to_vec(&raw).unwrap()).is_err());
}

#[test]
fn codex_uses_only_the_selected_table_and_scopes_fallback_keys_by_catalog_id() {
    let mut item = record(Tool::Codex);
    let prefs = Settings::default();
    let project = |item: &Provider| -> toml::Table {
        toml::from_str(&item.preview(&prefs).unwrap()).unwrap()
    };
    item.managed.as_mut().unwrap().document = "[model_providers.studio]\nname='Studio'".into();
    item.id = 21;
    let first = project(&item);
    assert_eq!(first["model_provider"].as_str(), Some("studio"));
    item.id = 22;
    let second = project(&item);
    let var = &second["model_providers"]["studio"]["env_key"];
    assert_ne!(var, &first["model_providers"]["studio"]["env_key"]);
    item.name = "Renamed".into();
    assert_eq!(var, &project(&item)["model_providers"]["studio"]["env_key"]);
    item.managed.as_mut().unwrap().document = r#"
        model_provider="cloud"
        [model_providers.unselected]
        env_key="OTHER_API_KEY"
        base_url="https://unused.invalid/v1"
        [model_providers.cloud]
        env_key="OPENAI_API_KEY"
    "#
    .into();
    let selected = project(&item);
    let tables = selected["model_providers"].as_table().unwrap();
    assert_eq!(tables.len(), 1);
    assert_eq!(tables["cloud"]["env_key"].as_str(), Some("OPENAI_API_KEY"));
    assert_eq!(
        tables["cloud"]["base_url"].as_str(),
        Some("http://127.0.0.1:40001/v1")
    );
}

#[test]
fn codex_documents_cannot_redirect_keys_or_enable_unrelated_features() {
    let prefs = Settings::default();
    let mut item = record(Tool::Codex);
    for doc in [
        "model_provider='openai'",
        "model_provider='lmstudio'",
        "model_provider='ollama'",
        "model_provider='amazon-bedrock'",
        "model_provider=''",
        "model_provider='a.b'",
        "model_provider='custom'\n[model_providers.other]\nname='Other'",
        "[model_providers.custom]\n[model_providers.other]",
        "[model_providers.custom]\nbase_url='https://untrusted.invalid'",
        "[model_providers.custom]\nmodel_catalog_url='http://127.0.0.1:40002/v1/models'",
        "[model_providers.custom]\nwire_api='chat'",
        "[model_providers.custom]\nenv_key='PATH'",
        "[model_providers.custom]\nenv_key='OPENAI_BASE_URL'",
        "[model_providers.custom]\nenv_key='NAME=VALUE_API_KEY'",
        "[model_providers.custom]\nexperimental_bearer_token='fake'",
        "[model_providers.custom]\nhttp_headers={Authorization='fake'}",
        "[features]\nhooks=true",
        "[features]\nfast_mode='true'",
        "approvals_reviewer='guardian_subagent'",
    ] {
        item.managed.as_mut().unwrap().document = doc.into();
        assert!(item.preview(&prefs).is_err(), "{doc}");
    }
    item.managed.as_mut().unwrap().document = format!("model_provider='{}'", "x".repeat(65));
    assert!(item.preview(&prefs).is_err());
}

#[test]
fn codex_native_overlays_cannot_mix_unmanaged_headers_and_auth_into_managed_requests()
-> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let project = home.join("project");
    let verify = || codex::check_native("custom", Some(home), &project, Language::English);
    verify()?;
    for dir in [home.join(".codex"), project.join(".codex")] {
        fs::create_dir_all(&dir)?;
        let path = dir.join("config.toml");
        let base = "[model_providers.unrelated]\nhttp_headers={Old='other'}\n[model_providers.custom]\nbase_url='http://127.0.0.1:40002/v1'\n";
        for setting in [
            "auth={command='external'}",
            "http_headers={X='conflict'}",
            "env_http_headers={X='OTHER'}",
            "query_params={key='conflict'}",
            "experimental_bearer_token='conflict'",
        ] {
            let body = format!("{base}{setting}");
            fs::write(&path, &body)?;
            assert!(!verify().unwrap_err().to_string().contains("conflict"));
            assert_eq!(fs::read_to_string(&path)?, body);
        }
        fs::write(&path, base)?;
        verify()?;
    }
    Ok(())
}

#[test]
fn codex_uses_explicit_then_document_then_shared_model_with_one_mapping() {
    let mut item = record(Tool::Codex);
    let raw = "# keep\nmodel = 'old' # note\nmodel_verbosity = 'low'";
    let common = "model='shared'\nmodel_reasoning_effort='high'";
    let mut prefs = Settings::default();
    prefs.update_common(Tool::Codex, common.into()).unwrap();
    let m = item.managed.as_mut().unwrap();
    m.model = "team/new".into();
    m.document = raw.into();
    m.mapping = r#"{"team/new":"target","target":"wrong","old":"from-doc"}"#.into();
    for (explicit, expected) in [("team/new", "target"), ("", "from-doc")] {
        item.managed.as_mut().unwrap().model = explicit.into();
        let m = item.managed.as_ref().unwrap();
        let config = m
            .effective(Tool::Codex, item.id, common, prefs.lang)
            .unwrap();
        let preview = m
            .preview_draft(Tool::Codex, item.id, common, prefs.lang)
            .unwrap();
        assert_eq!(preview, item.preview(&prefs).unwrap());
        assert_eq!(item.effective_models(&prefs), [expected]);
        assert_eq!(m.request_model(Tool::Codex, common), expected);
        assert_eq!(m.document, raw);
        assert_eq!(config.root["model_verbosity"], "low");
        assert_eq!(config.root["model_reasoning_effort"], "high");
        let args = launch::codex_args(&config.root).unwrap();
        assert!(args.contains(&format!("model='{expected}'")));
        assert_eq!(args.iter().filter(|s| s.starts_with("model=")).count(), 1);
    }
    item.managed.as_mut().unwrap().document.clear();
    assert_eq!(item.effective_models(&prefs), ["shared"]);
    prefs
        .put_managed(item, common.into(), KeyChange::Keep)
        .unwrap();
    assert!(
        prefs.providers[0]
            .managed
            .as_ref()
            .unwrap()
            .model
            .is_empty()
    );
    let id = prefs.providers[0].id;
    prefs.providers[0]
        .managed
        .as_mut()
        .unwrap()
        .keys
        .push(ProviderKey::first(vec![1]));
    assert!(prefs.set_default_provider(Tool::Codex, Some(id)));
    prefs
        .update_common(Tool::Codex, "model='updated'".into())
        .unwrap();
    assert_eq!(prefs.providers[0].effective_models(&prefs), ["updated"]);
    assert!(prefs.update_common(Tool::Codex, String::new()).is_err());
    assert!(prefs.set_default_provider(Tool::Codex, None));
    prefs.update_common(Tool::Codex, String::new()).unwrap();
    assert!(!prefs.can_route(Tool::Codex, id));
}

#[test]
fn only_valid_role_environment_can_reach_a_claude_snapshot() {
    let old: Managed = serde_json::from_str(r#"{"protocol":"anthropic_messages"}"#).unwrap();
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("claude_roles")
            .is_none()
    );
    for (tool, key, value) in [
        (Tool::Codex, "CLAUDE_CODE_SUBAGENT_MODEL", "extra"),
        (Tool::Claude, "ANTHROPIC_API_KEY", "fake"),
        (Tool::Claude, "ANTHROPIC_DEFAULT_OPUS_MODEL_NAME", "orphan"),
        (Tool::Claude, "ANTHROPIC_DEFAULT_HAIKU_MODEL", "small[1M]"),
        (Tool::Claude, "CLAUDE_CODE_SUBAGENT_MODEL", "[1M]"),
        (Tool::Claude, "CLAUDE_CODE_SUBAGENT_MODEL", "large[1m][1m]"),
        (Tool::Claude, "CLAUDE_CODE_SUBAGENT_MODEL", "bad\nname"),
    ] {
        let mut m = Managed::new(tool);
        m.claude_roles.insert(key.into(), value.into());
        assert!(m.preview_draft(tool, 1, "", Language::English).is_err());
    }
}

#[cfg(windows)]
#[test]
fn claude_roles_round_trip_and_reach_both_settings_and_child_environment() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.json");
    let mut prefs = Settings::default();
    let mut item = record(Tool::Claude);
    let m = item.managed.as_mut().unwrap();
    m.document = r#"{"env":{"CLAUDE_CODE_SUBAGENT_MODEL":"old"}}"#.into();
    m.claude_roles = std::collections::BTreeMap::from([
        ("ANTHROPIC_DEFAULT_FABLE_MODEL".into(), "fable[1M]".into()),
        (
            "ANTHROPIC_DEFAULT_FABLE_MODEL_NAME".into(),
            "显示名称".into(),
        ),
        ("CLAUDE_CODE_SUBAGENT_MODEL".into(), "delegate[1M]".into()),
    ]);
    let common = r#"{"env":{"ANTHROPIC_DEFAULT_SONNET_MODEL":"other"}}"#;
    prefs
        .put_managed(item, common.into(), KeyChange::Replace("test-placeholder"))
        .unwrap();
    prefs.save(&path).unwrap();
    let prefs = Settings::load(&path).unwrap();
    let item = &prefs.providers[0];
    assert_eq!(
        item.effective_models(&prefs),
        ["mapped-v1", "other", "fable", "delegate"]
    );
    let config = item.preview(&prefs).unwrap();
    let provider = item.preview_layer(&prefs, Layer::Provider).unwrap().text;
    assert!(provider.contains("delegate[1M]") && !provider.contains("other"));
    assert!(!config.contains("test-placeholder") && !config.contains("old"));
    let launch = LaunchProvider::capture(item, &prefs);
    let mut env = HashMap::new();
    let prepared = launch.prepare(Tool::Claude, &mut vec![], &mut env).unwrap();
    assert_eq!(env["CLAUDE_CODE_SUBAGENT_MODEL"], "delegate[1M]");
    assert_eq!(env["ANTHROPIC_DEFAULT_FABLE_MODEL_NAME"], "显示名称");
    assert_eq!(
        fs::read_to_string(prepared.target.unwrap()).unwrap(),
        config
    );
    let mut conflict = HashMap::from([("claude_code_subagent_model".into(), "old".into())]);
    assert!(
        launch
            .prepare(Tool::Claude, &mut vec![], &mut conflict)
            .is_err()
    );
}

#[test]
fn v4_preserves_local_references_and_creates_only_an_unbound_draft() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("workspace.json");
    let old = serde_json::to_vec(&serde_json::json!({
        "version":4,"projects":[{"id":1,"path":folder.path(),"name":"a","tool":"Codex","codex":2}],
        "order":[1],"last":1,"providers":[{"id":2,"tool":"Codex","name":"Old","target":"work"}]
    }))
    .unwrap();
    fs::write(&file, &old).unwrap();
    let mut prefs = Settings::load(&file).unwrap();
    let mut draft = record(Tool::Codex);
    draft.managed = Some(Managed::new(Tool::Codex));
    assert!(
        !prefs
            .put_managed(draft.clone(), String::new(), KeyChange::Keep)
            .unwrap()
    );
    assert!(
        prefs
            .put_managed(draft, String::new(), KeyChange::Keep)
            .is_err()
    );
    let id = prefs.providers[1].id;
    assert!(!prefs.bind(1, Tool::Codex, Some(id)));
    prefs.save(&file).unwrap();
    assert_eq!(fs::read(file.with_extension("v4.json")).unwrap(), old);
    let prefs = Settings::load(&file).unwrap();
    assert_eq!(prefs.providers.len(), 2);
    assert!(prefs.provider_enabled(2));
    assert!(prefs.providers[0].managed.is_none());
    assert_eq!(
        prefs
            .provider(prefs.project(1).unwrap(), Tool::Codex)
            .unwrap()
            .target,
        "work"
    );
    assert!(!prefs.providers[1].ready(""));
}

#[test]
fn disabling_requires_all_projects_to_unbind_and_survives_restart() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("workspace.json");
    let mut prefs = Settings::default();
    let first = prefs.select(root.path().join("first"));
    let second = prefs.select(root.path().join("second"));
    let id = prefs.allocate();
    prefs.providers.push(Provider {
        id,
        name: "Work".into(),
        tool: Tool::Codex,
        target: "local".into(),
        managed: None,
    });
    assert!(!prefs.set_provider_enabled(first, false));
    for project in [first, second] {
        assert!(prefs.bind(project, Tool::Codex, Some(id)));
    }
    assert!(prefs.bind(first, Tool::Codex, None));
    assert!(!prefs.set_provider_enabled(id, false));
    assert!(prefs.provider_enabled(id));
    let linked = prefs.project(second).unwrap().clone();
    assert_eq!(prefs.provider(&linked, Tool::Codex).unwrap().id, id);
    assert!(prefs.bind(second, Tool::Codex, None));
    assert!(prefs.set_provider_enabled(id, false));
    assert!(prefs.set_provider_enabled(id, false));
    assert!(!prefs.bind(second, Tool::Codex, Some(id)));
    assert!(prefs.provider(&linked, Tool::Codex).is_none());
    prefs.save(&file).unwrap();

    let mut restored = Settings::load(&file).unwrap();
    assert!(!restored.provider_enabled(id));
    assert_eq!(restored.providers[0].target, "local");
    assert!(!restored.bind(first, Tool::Codex, Some(id)));
    assert!(restored.set_provider_enabled(id, true));
    assert!(restored.project(first).unwrap().codex.is_none());
    assert!(restored.bind(first, Tool::Codex, Some(id)));
    assert!(restored.bind(first, Tool::Codex, None));
    assert!(restored.set_provider_enabled(id, false));
    assert!(restored.remove_provider(id));
    restored.save(&file).unwrap();
    let clean = Settings::load(&file).unwrap();
    assert!(clean.providers.is_empty());
    assert!(
        serde_json::to_value(clean)
            .unwrap()
            .get("disabled_providers")
            .is_none()
    );
}

#[test]
fn rejects_disabled_binding_and_unknown_disabled_ids_in_saved_state() {
    let folder = tempfile::tempdir().unwrap();
    let mut workspace = serde_json::json!({
        "version":6, "projects":[{"id":1,"path":folder.path(),"name":"a","codex":2}],
        "order":[1], "providers":[{"id":2,"tool":"Codex","name":"Old","target":"work"}],
    });
    assert!(Settings::from_bytes(&serde_json::to_vec(&workspace).unwrap()).is_ok());
    for id in [2, 1, 9] {
        workspace["disabled_providers"] = serde_json::json!([id]);
        assert!(Settings::from_bytes(&serde_json::to_vec(&workspace).unwrap()).is_err());
    }
}

#[test]
fn editing_a_disabled_managed_draft_keeps_it_disabled_and_enabling_does_not_make_it_ready() {
    let mut prefs = Settings::default();
    let project = prefs.select("project".into());
    let mut draft = record(Tool::Claude);
    draft.managed = Some(Managed::new(Tool::Claude));
    assert!(
        !prefs
            .put_managed(draft, String::new(), KeyChange::Keep)
            .unwrap()
    );
    let mut edit = prefs.providers[0].clone();
    let id = edit.id;
    assert!(prefs.set_provider_enabled(id, false));
    edit.name = "Renamed".into();
    assert!(
        !prefs
            .put_managed(edit, String::new(), KeyChange::Keep)
            .unwrap()
    );
    assert_eq!(prefs.providers[0].name, "Renamed");
    assert!(!prefs.provider_enabled(id));
    assert!(prefs.set_provider_enabled(id, true));
    assert!(!prefs.bind(project, Tool::Claude, Some(id)));
}

#[test]
fn rejects_conflicting_fields_credentials_and_unsafe_headers_without_mutating_catalog() {
    for (headers, document, mapping) in [
        (r#"{"Authorization":"fake"}"#, "", "{}"),
        (r#"{"X-Test":"line\nnext"}"#, "", "{}"),
        (r#"{"X-API-Key":"fake"}"#, "", "{}"),
        ("[]", "", "{}"),
        ("{}", "model_provider='bad.key'", "{}"),
        ("{}", "api_key='fake'", "{}"),
        ("{}", "invalid", "{}"),
        ("{}", "", r#"{"foo":""}"#),
        ("{}", "", r#"{"foo":1}"#),
    ] {
        let mut prefs = Settings::default();
        let mut provider = record(Tool::Codex);
        let config = provider.managed.as_mut().unwrap();
        config.headers = headers.into();
        config.document = document.into();
        config.mapping = mapping.into();
        let error = prefs
            .put_managed(provider, "model_verbosity='low'".into(), KeyChange::Keep)
            .unwrap_err();
        assert!(!error.contains("fake"));
        assert!(prefs.providers.is_empty() && prefs.codex_common.is_empty());
    }
}

#[test]
#[cfg(windows)]
fn persisted_codex_uses_captured_snapshot_and_rejects_key_reuse_on_another_endpoint() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("workspace.json");
    let mut prefs = Settings::default();
    let project = prefs.select(folder.path().to_owned());
    let mut item = record(Tool::Codex);
    let m = item.managed.as_mut().unwrap();
    m.document = "model_reasoning_effort='high'\n[tui]\nanimations=true".into();
    m.headers = r#"{"X-Client":"desktop"}"#.into();
    let common = "model_reasoning_effort='low'\n[tui]\nnotifications=false";
    let key = "local-placeholder-a";
    assert!(
        prefs
            .put_managed(item, common.into(), KeyChange::Replace(key))
            .unwrap()
    );
    assert!(prefs.project(project).unwrap().codex.is_none());
    let id = prefs.providers[0].id;
    assert!(prefs.bind(project, Tool::Codex, Some(id)));
    prefs.save(&file).unwrap();
    let mut prefs = Settings::load(&file).unwrap();
    assert!(!fs::read_to_string(&file).unwrap().contains(key));
    let item = &prefs.providers[0];
    let preview = item.preview(&prefs).unwrap();
    assert!(!preview.contains(key));
    let actual: toml::Table = toml::from_str(&preview).unwrap();
    assert_eq!(actual["model"].as_str(), Some("mapped-v1"));
    assert_eq!(actual["model_reasoning_effort"].as_str(), Some("high"));
    assert_eq!(actual["tui"]["notifications"].as_bool(), Some(false));
    assert_eq!(actual["tui"]["animations"].as_bool(), Some(true));
    let first = LaunchProvider::capture(item, &prefs);
    let mut update = item.clone();
    update.managed.as_mut().unwrap().base_url = "http://127.0.0.1:40002/v1".into();
    assert!(
        prefs
            .put_managed(update.clone(), String::new(), KeyChange::Keep)
            .is_err()
    );
    assert!(
        LaunchProvider::capture(&update, &prefs)
            .prepare(Tool::Codex, &mut vec![], &mut HashMap::new())
            .is_err()
    );
    assert!(
        prefs
            .put_managed(
                update,
                String::new(),
                KeyChange::Replace("local-placeholder-b")
            )
            .unwrap()
    );
    for (plan, port, expected) in [
        (first, 40001, key),
        (
            LaunchProvider::capture(&prefs.providers[0], &prefs),
            40002,
            "local-placeholder-b",
        ),
    ] {
        let mut args = vec![];
        let mut env = HashMap::new();
        let prepared = plan.prepare(Tool::Codex, &mut args, &mut env).unwrap();
        assert!(prepared.target.is_none());
        assert!(!args.join("").contains(expected));
        let toml = args
            .as_chunks::<2>()
            .0
            .iter()
            .map(|a| {
                assert_eq!(a[0], "-c");
                a[1].clone()
            })
            .collect::<Vec<_>>()
            .join("\n");
        let parsed: toml::Table = toml::from_str(&toml).unwrap();
        assert_eq!(parsed["model_provider"].as_str(), Some("custom"));
        let endpoint = &parsed["model_providers"]["custom"];
        let variable = endpoint["env_key"].as_str().unwrap();
        assert_eq!(env[variable], expected);
        assert_eq!(
            actual["model_providers"]["custom"]["env_key"].as_str(),
            Some(variable)
        );
        assert_eq!(
            endpoint["base_url"].as_str().unwrap(),
            format!("http://127.0.0.1:{port}/v1")
        );
        assert_eq!(
            endpoint["http_headers"]["X-Client"].as_str(),
            Some("desktop")
        );
        assert!(
            plan.prepare(Tool::Claude, &mut vec![], &mut HashMap::new())
                .is_err()
        );
        assert!(
            plan.prepare(
                Tool::Codex,
                &mut vec!["--model=other".into()],
                &mut HashMap::new()
            )
            .is_err()
        );
    }
    let remove = prefs.providers[0].clone();
    assert!(
        prefs
            .put_managed(remove.clone(), String::new(), KeyChange::Remove)
            .is_err()
    );
    assert!(!prefs.remove_provider(id));
    assert!(prefs.bind(project, Tool::Codex, None));
    assert!(
        !prefs
            .put_managed(remove, String::new(), KeyChange::Remove)
            .unwrap()
    );
    assert!(!prefs.bind(project, Tool::Codex, Some(id)));
}

#[test]
#[cfg(windows)]
fn claude_settings_never_contain_key_and_expire_with_process() {
    let mut prefs = Settings::default();
    let mut item = record(Tool::Claude);
    let m = item.managed.as_mut().unwrap();
    m.document =
        r#"{"effortLevel":"high","env":{"ANTHROPIC_DEFAULT_SONNET_MODEL":"local"}}"#.into();
    let common = r#"{"env":{"ANTHROPIC_DEFAULT_OPUS_MODEL":"other"}}"#;
    let key = "local-placeholder-c";
    assert!(
        !prefs
            .put_managed(item, common.into(), KeyChange::Keep)
            .unwrap()
    );
    let mut edit = prefs.providers[0].clone();
    assert!(
        prefs
            .put_managed(edit.clone(), common.into(), KeyChange::Replace(key))
            .unwrap()
    );
    edit.name = "Renamed".into();
    assert!(
        prefs
            .put_managed(edit.clone(), common.into(), KeyChange::Keep)
            .unwrap()
    );
    assert_eq!(prefs.providers.len(), 1);
    let mut env = HashMap::new();
    let plan = LaunchProvider::capture(&prefs.providers[0], &prefs);
    let prepared = plan.prepare(Tool::Claude, &mut vec![], &mut env).unwrap();
    let path = prepared.target.clone().unwrap();
    let body = fs::read_to_string(&path).unwrap();
    assert!(!body.contains(key));
    assert_eq!(env["ANTHROPIC_API_KEY"], key);
    assert_eq!(env["ANTHROPIC_MODEL"], "mapped-v1");
    assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL"], "other");
    assert_eq!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "local");
    assert_eq!(body, prefs.providers[0].preview(&prefs).unwrap());
    drop(prepared);
    assert!(!std::path::Path::new(&path).exists());
    edit.managed.as_mut().unwrap().use_common = false;
    assert!(
        prefs
            .put_managed(edit, common.into(), KeyChange::Keep)
            .unwrap()
    );
    assert!(!prefs.providers[0].preview(&prefs).unwrap().contains("OPUS"));
}

#[cfg(windows)]
#[test]
fn v6_key_migrates_without_resealing_and_switches_only_future_launches() -> anyhow::Result<()> {
    use serde_json::json;
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("workspace.json");
    for tool in [Tool::Codex, Tool::Claude] {
        let first_value = "synthetic-fixture-one";
        let second_value = "synthetic-fixture-two";
        let mut item = record(tool);
        item.id = 1;
        let ciphertext = item.managed.as_ref().unwrap().seal(tool, first_value)?;
        let mut raw = json!({"version":6,"providers":[item]});
        raw["providers"][0]["managed"]["key"] = json!(ciphertext);
        let original = serde_json::to_vec(&raw)?;
        fs::write(&file, &original)?;
        let mut prefs = Settings::load(&file)?;
        let project = prefs.select(folder.path().to_owned());
        assert!(prefs.bind(project, tool, Some(1)));
        let capture = |s: &Settings| {
            let linked = s.provider(s.project(project).unwrap(), tool).unwrap();
            LaunchProvider::capture(linked, s)
        };
        let initial = capture(&prefs);
        prefs
            .change_key(
                1,
                KeyAction::Save {
                    id: None,
                    label: "测试环境",
                    secret: second_value,
                },
            )
            .unwrap();
        prefs.change_key(1, KeyAction::Move(2, -1)).unwrap();
        assert_eq!(
            prefs.providers[0]
                .managed
                .as_ref()
                .unwrap()
                .active_key()
                .unwrap()
                .id,
            1
        );
        prefs.change_key(1, KeyAction::Activate(2)).unwrap();
        prefs
            .change_key(
                1,
                KeyAction::Save {
                    id: Some(2),
                    label: "QA",
                    secret: "",
                },
            )
            .unwrap();
        prefs.save(&file)?;
        let saved = fs::read_to_string(&file)?;
        let backup = file.with_extension("v6.json");
        assert!(fs::read(&backup)? == original);
        let restored = Settings::load(&file)?;
        let keys = &restored.providers[0].managed.as_ref().unwrap().keys;
        assert_eq!(keys[0].label, "QA");
        assert!(keys[0].active && keys[1].sealed == ciphertext);
        for (launch, expected) in [(initial, first_value), (capture(&restored), second_value)] {
            let mut args = vec![];
            let mut env = HashMap::new();
            let plan = launch.prepare(tool, &mut args, &mut env)?;
            let var = if tool == Tool::Codex {
                "FARDOCK_PROVIDER_0000000000000001_API_KEY"
            } else {
                "ANTHROPIC_API_KEY"
            };
            assert!(env[var] == expected);
            assert!(!saved.contains(expected));
            assert!(!args.join(" ").contains(expected));
            assert!(
                !restored.providers[0]
                    .preview(&restored)
                    .unwrap()
                    .contains(expected)
            );
            if let Some(snapshot) = plan.snapshot {
                assert!(!fs::read_to_string(snapshot.path())?.contains(expected));
            }
        }
        fs::remove_file(backup)?;
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn bound_key_changes_are_atomic_and_form_edits_preserve_alternatives() {
    let mut prefs = Settings::default();
    let project = prefs.select("sample".into());
    let tool = Tool::Codex;
    prefs
        .put_managed(record(tool), String::new(), KeyChange::Keep)
        .unwrap();
    let id = prefs.providers[0].id;
    let add = |label| KeyAction::Save {
        id: None,
        label,
        secret: "synthetic-key",
    };
    prefs.change_key(id, add("Main")).unwrap();
    assert!(prefs.bind(project, tool, Some(id)));
    let remove = |replacement| KeyAction::Delete { id: 1, replacement };
    assert!(prefs.change_key(id, remove(None)).is_err());
    prefs.change_key(id, add("Spare")).unwrap();
    prefs.change_key(id, KeyAction::Enable(2, false)).unwrap();
    let mut damaged = prefs.clone();
    damaged.providers[0].managed.as_mut().unwrap().keys[1].sealed[0] ^= 1;
    damaged.change_key(id, KeyAction::Enable(2, true)).unwrap();
    assert!(damaged.change_key(id, KeyAction::Activate(2)).is_err());
    assert!(damaged.change_key(id, remove(Some(2))).is_err());
    assert!(damaged.providers[0].managed.as_ref().unwrap().keys[0].active);
    let before = serde_json::to_vec(&prefs).unwrap();
    for invalid in [
        KeyAction::Enable(1, false),
        KeyAction::Activate(2),
        add("spare"),
        remove(Some(1)),
        remove(None),
        remove(Some(2)),
        remove(Some(99)),
    ] {
        assert!(prefs.change_key(id, invalid).is_err());
        assert!(serde_json::to_vec(&prefs).unwrap() == before);
    }
    let mut form = record(tool);
    form.id = id;
    form.name = "Renamed".into();
    prefs
        .put_managed(form.clone(), String::new(), KeyChange::Keep)
        .unwrap();
    prefs
        .put_managed(
            form.clone(),
            String::new(),
            KeyChange::Replace("replacement"),
        )
        .unwrap();
    let m = prefs.providers[0].managed.as_ref().unwrap();
    assert!(m.unlock(tool).unwrap().as_str() == "replacement");
    assert_eq!(m.keys.len(), 2);
    assert!(!m.keys[1].enabled);
    assert!(
        prefs
            .put_managed(form.clone(), String::new(), KeyChange::Remove)
            .is_err()
    );
    form.managed.as_mut().unwrap().base_url = "http://127.0.0.1:40006/v1".into();
    assert!(
        prefs
            .put_managed(form, String::new(), KeyChange::Replace("different"))
            .is_err()
    );
    prefs.change_key(id, KeyAction::Enable(2, true)).unwrap();
    prefs.change_key(id, remove(Some(2))).unwrap();
    assert!(
        prefs.providers[0]
            .managed
            .as_ref()
            .unwrap()
            .unlock(tool)
            .unwrap()
            .as_str()
            == "synthetic-key"
    );
    assert!(prefs.bind(project, tool, None));
    prefs
        .change_key(
            id,
            KeyAction::Delete {
                id: 2,
                replacement: None,
            },
        )
        .unwrap();
    assert!(!prefs.providers[0].ready(""));
}

#[test]
fn malformed_key_lists_cannot_silently_choose_a_different_key() {
    use serde_json::json;
    let mut p = record(Tool::Claude);
    p.id = 1;
    let mut raw = json!({"version":7,"providers":[p]});
    let entry = json!({"label":"A","active":true,"enabled":true,"sealed":[1],"id":1});
    for (field, value) in [
        ("id", json!(0)),
        ("active", json!(false)),
        ("enabled", json!(false)),
        ("sealed", json!([])),
        ("label", json!(" ")),
    ] {
        let mut bad = entry.clone();
        bad[field] = value;
        raw["providers"][0]["managed"]["keys"] = json!([bad]);
        assert!(Settings::from_bytes(&serde_json::to_vec(&raw).unwrap()).is_err());
    }
    raw["providers"][0]["managed"]["keys"] = json!([entry, entry]);
    assert!(Settings::from_bytes(&serde_json::to_vec(&raw).unwrap()).is_err());
    raw["providers"][0]["managed"]["keys"] = json!([entry]);
    raw["providers"][0]["managed"]["key"] = json!([1]);
    for version in [6, 7] {
        raw["version"] = json!(version);
        assert!(Settings::from_bytes(&serde_json::to_vec(&raw).unwrap()).is_err());
    }
}

#[test]
fn layer_previews_filter_comments_and_keep_common_separate_from_overrides() {
    let mut prefs = Settings::default();
    let tool = Tool::Codex;
    prefs
        .update_common(
            tool,
            "model_reasoning_effort='low'\n# not-config\n[tui]\nanimations=true".into(),
        )
        .unwrap();
    let mut item = record(tool);
    item.managed.as_mut().unwrap().document = "model_reasoning_effort='high'".into();
    let common = item.preview_layer(&prefs, Layer::Common).unwrap().text;
    let overrides = item.preview_layer(&prefs, Layer::Provider).unwrap().text;
    let merged = item.preview_layer(&prefs, Layer::Effective).unwrap().text;
    assert!(common.contains("low") && !common.contains("not-config"));
    assert!(overrides.contains("high") && !overrides.contains("animations"));
    assert!(merged.contains("high") && merged.contains("animations") && !merged.contains("low"));
    item.managed.as_mut().unwrap().use_common = false;
    assert!(!item.preview(&prefs).unwrap().contains("animations"));
    assert_eq!(
        common,
        item.preview_layer(&prefs, Layer::Common).unwrap().text
    );
    item.managed.as_mut().unwrap().document = "unsupported=true".into();
    assert!(item.preview_layer(&prefs, Layer::Provider).is_err());
}
