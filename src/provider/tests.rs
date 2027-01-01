use super::*;
use std::{collections::HashMap, fs};
#[cfg(target_os = "macos")]
mod macos;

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
    let cli: toml::Table = toml::from_str(&cfg.preview().unwrap()).unwrap();
    assert_eq!(cli["model_provider"].as_str(), Some("team-a_2"));
    assert_eq!(cli["model_providers"].as_table().unwrap().len(), 1);
    assert_eq!(cli["model"].as_str(), Some("mapped-v1"));
    assert_eq!(cli["model_reasoning_effort"].as_str(), Some("xhigh"));
    assert_eq!(cli["features"]["fast_mode"].as_bool(), Some(true));
    assert_eq!(
        cli["features"]["api_key_model_discovery"].as_bool(),
        Some(true)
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
fn codex_documents_cannot_redirect_keys_or_use_invalid_managed_fields() {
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
        "[features]\nfast_mode='true'",
    ] {
        item.managed.as_mut().unwrap().document = doc.into();
        assert!(item.preview(&prefs).is_err(), "{doc}");
    }
    item.managed.as_mut().unwrap().document = format!("model_provider='{}'", "x".repeat(65));
    assert!(item.preview(&prefs).is_err());
}

#[test]
fn only_explicit_interactive_resume_ids_select_a_thread() {
    let id = "12345678-9abc-1234-8abc-112233445566";
    let parse = |line: &str| {
        codex::resume_uuid(
            &line
                .split_whitespace()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        )
    };
    for prefix in [
        "resume",
        "--no-daemon resume",
        "resume --no-alt-screen",
        "-s read-only resume",
    ] {
        assert_eq!(
            parse(&format!("{prefix}  {id} --no-alt-screen")).as_deref(),
            Some(id)
        );
    }
    for prefix in [
        "-- resume",
        "exec resume",
        "resume --last",
        "resume --",
        "fork",
        "resume name",
        "--image resume",
        "prompt resume",
    ] {
        assert_eq!(parse(&format!("{prefix} {id}")), None);
    }
    assert_eq!(parse("resume"), None);
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
fn project_resume_uses_verified_table_and_current_binding_only() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let project = home.join("project");
    let sessions = home.join(".codex/sessions/2026/12/29");
    fs::create_dir_all(&sessions)?;
    fs::create_dir_all(&project)?;
    let sid = "12345678-9abc-1234-8abc-112233445566";
    let file = sessions.join(format!("rollout-2026-12-29T10-00-00-{sid}.jsonl"));
    let args = vec!["resume".into(), sid.into(), "--no-alt-screen".into()];
    let meta = serde_json::json!({"type":"session_meta","payload":{"id":sid,"cwd":project,
        "model_provider":"legacy","base_url":"https://untrusted.invalid"}});
    let data = format!("{meta}\n");
    for (name, port, key) in [("alpha", 40001, "qa-one"), ("beta", 40002, "qa-two")] {
        let endpoint = format!("http://127.0.0.1:{port}/v1");
        let mut prefs = Settings::default();
        let mut item = record(Tool::Codex);
        let m = item.managed.as_mut().unwrap();
        m.base_url = endpoint.clone();
        m.document = format!("[model_providers.{name}]\nenv_key='TEAM_API_KEY'");
        prefs
            .put_managed(item, String::new(), KeyChange::Replace(key))
            .unwrap();
        let plan = || LaunchProvider::capture(&prefs.providers[0], &prefs);
        let resume = |cwd: &std::path::Path| {
            let mut p = plan();
            p.project_resume(&args, cwd, "", Some(home))?;
            anyhow::Ok(p)
        };
        fs::write(&file, &data)?;
        assert!(resume(home).is_err());
        let mut env = HashMap::new();
        let mut prepared = resume(&project)?.prepare(Tool::Codex, &args, &mut env)?;
        prepared.materialize(Some(home), &project, prefs.lang)?;
        let profile = |target: Option<String>| {
            home.join(".codex")
                .join(format!("{}.config.toml", target.unwrap()))
        };
        let body = fs::read_to_string(profile(prepared.target))?;
        let doc: toml::Table = toml::from_str(&body)?;
        assert_eq!(doc["model_provider"].as_str(), Some("legacy"));
        assert_eq!(
            doc["model_providers"]["legacy"]["base_url"].as_str(),
            Some(endpoint.as_str())
        );
        assert_eq!(env["TEAM_API_KEY"], key);
        assert!(!body.contains(key) && !body.contains("untrusted"));
        assert_eq!(fs::read_to_string(&file)?, data);
        let mut subagent = meta.clone();
        subagent["payload"]["source"] =
            serde_json::json!({"subagent":{"thread_spawn":{"parent_thread_id":sid}}});
        fs::write(&file, format!("{subagent}\n"))?;
        assert!(resume(&project).is_err());
        fs::remove_file(&file)?;
        assert!(resume(&project).is_err());

        let global = home.join(".codex/config.toml");
        let native = format!(
            "[model_providers.{name}]\nbase_url='{endpoint}'\nexperimental_bearer_token='native-only'"
        );
        fs::write(&global, &native)?;
        let launch = || {
            let mut env = HashMap::new();
            let mut p = plan().prepare(Tool::Codex, &[], &mut env)?;
            p.materialize(Some(home), &project, prefs.lang)?;
            assert_eq!(env["TEAM_API_KEY"], key);
            anyhow::Ok(fs::read_to_string(profile(p.target))?)
        };
        let text = launch()?;
        assert!(!text.contains("native-only") && !text.contains(key));
        let doc: toml::Table = toml::from_str(&text)?;
        assert_eq!(
            doc["model_providers"][name]["experimental_bearer_token"].as_str(),
            Some("")
        );
        assert_eq!(fs::read_to_string(&global)?, native);
        fs::write(&global, native.replace(&endpoint, "http://127.0.0.1:9/v1"))?;
        assert!(launch().is_err());
        fs::write(&global, &native)?;
        let local = project.join(".codex/config.toml");
        fs::create_dir_all(local.parent().unwrap())?;
        fs::write(&local, &native)?;
        assert!(launch().is_err());
        fs::remove_file(local)?;
    }
    Ok(())
}

#[test]
fn codex_native_overlays_cannot_mix_unmanaged_headers_and_auth_into_managed_requests()
-> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let project = home.join("project");
    let verify = || {
        codex::check_native(
            "custom",
            Some(home),
            &project,
            &mut String::new(),
            Language::English,
        )
    };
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
        let snapshot: toml::Table = toml::from_str(&config.preview().unwrap()).unwrap();
        assert_eq!(snapshot["model"].as_str(), Some(expected));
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

#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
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
    let prepared = launch.prepare(Tool::Claude, &[], &mut env).unwrap();
    assert_eq!(env["CLAUDE_CODE_SUBAGENT_MODEL"], "delegate[1M]");
    assert_eq!(env["ANTHROPIC_DEFAULT_FABLE_MODEL_NAME"], "显示名称");
    assert_eq!(
        fs::read_to_string(prepared.target.unwrap()).unwrap(),
        config
    );
    let mut conflict = HashMap::from([("claude_code_subagent_model".into(), "old".into())]);
    assert!(launch.prepare(Tool::Claude, &[], &mut conflict).is_err());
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
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
fn remote_http_requires_consent_and_keys_stay_bound_after_reload() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("workspace.json");
    let mut prefs = Settings::default();
    let project = prefs.select(temp.path().to_owned());
    let mut item = record(Tool::Codex);
    let url = "http://provider.invalid:8080/v1";
    let key = "not-a-live-api-key";
    item.managed.as_mut().unwrap().base_url = url.into();
    assert!(
        prefs
            .put_managed(item.clone(), String::new(), KeyChange::Replace(key))
            .is_err()
    );
    assert!(
        fetch_models(Tool::Codex, url, key, None, false, false, false)
            .unwrap_err()
            .contains("Confirm HTTP")
    );
    item.managed.as_mut().unwrap().allow_http = true;
    assert!(
        prefs
            .put_managed(item, String::new(), KeyChange::Replace(key))
            .unwrap()
    );
    let id = prefs.providers[0].id;
    assert!(prefs.bind(project, Tool::Codex, Some(id)));
    prefs.save(&file)?;
    assert!(!fs::read_to_string(&file)?.contains(key));
    let saved = Settings::load(&file)?;
    let provider = saved
        .provider(saved.project(project).unwrap(), Tool::Codex)
        .unwrap();
    assert!(provider.preview(&saved).unwrap().contains(url));
    let mut env = HashMap::new();
    LaunchProvider::capture(provider, &saved).prepare(Tool::Codex, &[], &mut env)?;
    assert!(env.values().any(|v| v == key));
    let mut changed = provider.managed.clone().unwrap();
    changed.allow_http = false;
    assert!(changed.unlock(Tool::Codex).is_err());
    changed.allow_http = true;
    changed.base_url = "http://other.invalid".into();
    assert!(changed.unlock(Tool::Codex).is_err());
    Ok(())
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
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
            .prepare(Tool::Codex, &[], &mut HashMap::new())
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
        let args = vec![];
        let mut env = HashMap::new();
        let mut prepared = plan.prepare(Tool::Codex, &args, &mut env).unwrap();
        let dir = folder.path().join(".codex");
        fs::create_dir_all(&dir).unwrap();
        prepared
            .materialize(Some(folder.path()), folder.path(), prefs.lang)
            .unwrap();
        assert!(!args.join("").contains(expected));
        let path = dir.join(format!("{}.config.toml", prepared.target.as_ref().unwrap()));
        let toml = fs::read_to_string(&path).unwrap();
        assert!(!toml.contains(expected));
        drop(prepared);
        assert_eq!(fs::read_to_string(&path).unwrap(), toml);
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
            plan.prepare(Tool::Claude, &[], &mut HashMap::new())
                .is_err()
        );
        assert!(
            plan.prepare(Tool::Codex, &["--model=other".into()], &mut HashMap::new())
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
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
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
    let prepared = plan.prepare(Tool::Claude, &[], &mut env).unwrap();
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

#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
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
            let args = vec![];
            let mut env = HashMap::new();
            let plan = launch.prepare(tool, &args, &mut env)?;
            let var = if tool == Tool::Codex {
                "CLI_MANAGER_PROVIDER_0000000000000001_API_KEY"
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

#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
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
    assert!(
        item.preview_layer(&prefs, Layer::Provider)
            .unwrap()
            .text
            .contains("unsupported")
    );
}

#[test]
fn independent_source_patch_preserves_toml_and_projects_supported_fields() {
    let tool = Tool::Codex;
    let mut prefs = Settings::default();
    let common = "model_reasoning_effort='low'\n[tui]\nanimations=false";
    prefs
        .put_managed(record(tool), common.into(), KeyChange::Keep)
        .unwrap();
    let mut item = prefs.providers[0].clone();
    let raw = r#"model_provider = "studio"
model = "another"
disable_response_storage = true
model_reasoning_effort = "high"
personality = "pragmatic"
# 使用快速服务层
service_tier = "default"
model_auto_compact_token_limit = 272000
approvals_reviewer = "user"
model_context_window = 272000
# 自动压缩 token 限制
[model_providers.studio]
env_key = "STUDIO_API_KEY"
"#;
    let m = item.managed.as_ref().unwrap();
    let edited = m.edit_document(tool, item.id, &prefs, false, raw).unwrap();
    assert_ne!(edited.model, m.model);
    item.managed = Some(edited);
    prefs
        .put_managed(item, common.into(), KeyChange::Keep)
        .unwrap();
    let loaded = Settings::from_bytes(&serde_json::to_vec(&prefs).unwrap()).unwrap();
    let item = &loaded.providers[0];
    let m = item.managed.as_ref().unwrap();
    assert_eq!(
        item.preview_layer(&loaded, Layer::Source).unwrap().text,
        raw
    );
    let actual: serde_json::Value = toml::from_str(&item.preview(&loaded).unwrap()).unwrap();
    assert_eq!(actual["tui"]["animations"], false);
    let expected: serde_json::Value = toml::from_str(raw).unwrap();
    for (key, v) in expected.as_object().unwrap() {
        if !matches!(key.as_str(), "model_providers" | "disable_response_storage") {
            assert_eq!(&actual[key], v, "{key}");
        }
    }
    assert_eq!(
        actual["model_providers"]["studio"]["env_key"],
        "STUDIO_API_KEY"
    );
    assert!(
        item.preview_layer(&loaded, Layer::Effective)
            .unwrap()
            .legacy_storage
    );
    assert!(actual.get("disable_response_storage").is_none());
    for invalid in [
        "bad [",
        "# sk-qa-secret\nmodel='gpt-test'",
        "[model_providers.example]\nbase_url='https://other.invalid'",
    ] {
        assert!(
            m.edit_document(tool, item.id, &loaded, false, invalid)
                .is_err()
        );
    }
    assert_eq!(m.document, raw);
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
fn editing_one_key_or_auth_does_not_activate_it_or_rewrite_other_documents() {
    let mut prefs = Settings::default();
    let tool = Tool::Codex;
    let mut item = record(tool);
    let m = item.managed.as_mut().unwrap();
    m.document = "model_provider='team'".into();
    m.body = r#"{"reasoning":{"effort":"high"}}"#.into();
    prefs
        .put_managed(item, String::new(), KeyChange::Replace("first-placeholder"))
        .unwrap();
    let id = prefs.providers[0].id;
    prefs
        .change_key(
            id,
            KeyAction::Save {
                id: None,
                label: "Other",
                secret: "second-placeholder",
            },
        )
        .unwrap();
    let mut item = prefs.providers[0].clone();
    let m = item.managed.as_ref().unwrap();
    let active = m.keys[0].sealed.clone();
    for bad in [
        r#"{"OPENAI_API_KEY":"plaintext"}"#,
        r#"{"tokens":{}}"#,
        "{}",
        "[]",
    ] {
        assert!(m.edit_document(tool, id, &prefs, true, bad).is_err());
    }
    let auth = r#"{"OPENAI_API_KEY":"***","auth_mode":"apikey"}"#;
    item.managed = Some(m.edit_document(tool, id, &prefs, true, auth).unwrap());
    prefs
        .put_managed(
            item,
            String::new(),
            KeyChange::Selected(2, "replacement-placeholder"),
        )
        .unwrap();
    let disk = serde_json::to_string(&prefs).unwrap();
    assert!(!disk.contains("-placeholder"));
    let mut loaded = Settings::from_bytes(disk.as_bytes()).unwrap();
    let m = loaded.providers[0].managed.as_ref().unwrap();
    assert_eq!(m.keys[0].sealed, active);
    assert_eq!(&*m.unlock(tool).unwrap(), "first-placeholder");
    assert_eq!(m.document, "model_provider='team'");
    assert!(m.source(tool, "", true).contains("***"));
    loaded.change_key(id, KeyAction::Activate(2)).unwrap();
    let args = vec![];
    let mut env = HashMap::new();
    LaunchProvider::capture(&loaded.providers[0], &loaded)
        .prepare(tool, &args, &mut env)
        .unwrap();
    assert!(args.is_empty());
    assert!(
        loaded.providers[0]
            .preview(&loaded)
            .unwrap()
            .contains("model_reasoning_effort = \"high\"")
    );
    assert!(env.values().any(|v| v == "replacement-placeholder"));
    assert!(!args.join(" ").contains("placeholder"));
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
fn claude_full_document_round_trip_token_and_request_url() {
    let mut item = record(Tool::Claude);
    let mut prefs = Settings::default();
    let m = item.managed.as_mut().unwrap();
    m.claude_token = true;
    m.full_url = true;
    m.base_url.push_str("/messages");
    m.body = r#"{"thinking":{"budget_tokens":4096}}"#.into();
    let raw = r#"{"env":{"ANTHROPIC_MODEL":"unit","ANTHROPIC_DEFAULT_OPUS_MODEL":"new","ANTHROPIC_DEFAULT_OPUS_MODEL_NAME":"测试"}} "#;
    *m = m
        .edit_document(Tool::Claude, 1, &prefs, false, raw)
        .unwrap();
    prefs
        .put_managed(
            item,
            r#"{"permissions":{"allow":["Read"]},"future":{"list":[1,2]}}"#.into(),
            KeyChange::Replace("local-test"),
        )
        .unwrap();
    let loaded = Settings::from_bytes(&serde_json::to_vec(&prefs).unwrap()).unwrap();
    let item = &loaded.providers[0];
    let mut env = HashMap::new();
    let plan = LaunchProvider::capture(item, &loaded)
        .prepare(Tool::Claude, &[], &mut env)
        .unwrap();
    assert_eq!(env["ANTHROPIC_AUTH_TOKEN"], "local-test");
    assert_eq!(env["ANTHROPIC_API_KEY"], "");
    assert_eq!(env["ANTHROPIC_BASE_URL"], "http://127.0.0.1:40001");
    assert_eq!(env["ANTHROPIC_MODEL"], "unit");
    assert_eq!(env["ANTHROPIC_DEFAULT_OPUS_MODEL_NAME"], "测试");
    assert_eq!(env["MAX_THINKING_TOKENS"], "4096");
    let settings: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(plan.target.as_ref().unwrap()).unwrap()).unwrap();
    assert_eq!(settings["permissions"]["allow"][0], "Read");
    assert_eq!(settings["future"]["list"][1], 2);
    assert!(
        !fs::read_to_string(plan.target.unwrap())
            .unwrap()
            .contains("local-test")
    );
}

#[test]
fn unsupported_body_cannot_be_silently_persisted() {
    for tool in [Tool::Codex, Tool::Claude] {
        for body in [
            r#"{"authorization":"example"}"#,
            r#"{"reasoning":{"effort":"high"},"model":"different"}"#,
            "null",
            "[]",
        ] {
            let mut item = record(tool);
            item.managed.as_mut().unwrap().body = body.into();
            assert!(
                Settings::default()
                    .put_managed(item, String::new(), KeyChange::Keep)
                    .is_err()
            );
        }
    }
}

fn long_codex_source() -> String {
    let mut doc = r#"# 原文与层级必须保留
model_provider = "studio"
model = "gpt-5"
model_context_window = 272000
model_auto_compact_token_limit = 220000
[model_providers.studio]
wire_api = "responses"
env_key = "STUDIO_API_KEY"
request_max_retries = 3
[profiles.work]
model = "local"
[projects.'C:\sample']
trust_level = "trusted"
[features]
future_option = true
[tui]
status_line = ["model-name"]
[mcp_servers.chrome-mcp-server]
command = "example-only"
args = ["--test", "hello world"]
enabled = false
[mcp_servers.chrome-mcp-server.tools.chrome_navigate]
approval_mode = "approve"
[mcp_servers.chrome-mcp-server.tools.get_token]
approval_mode = "prompt"
[future]
items = ["A","B"]
[[future.rules]]
key = "keep"
"#
    .to_owned();
    for i in 0..500 {
        doc.push_str(&format!(
            "[mcp_servers.chrome-mcp-server.tools.example_{i}]\napproval_mode = \"approve\"\n"
        ));
    }
    doc
}

#[test]
fn original_mcp_document_round_trip() -> anyhow::Result<()> {
    let mut prefs = Settings::default();
    let mut item = record(Tool::Codex);
    let doc = long_codex_source();
    assert!(doc.len() > 32768);
    let m = item.managed.as_mut().unwrap();
    let mut editor = crate::editor::provider::code::Code::new("");
    editor.insert(&doc.replace('\n', "\r\n"));
    assert!(!editor.error);
    *m = m
        .edit_document(item.tool, 1, &prefs, false, editor.raw())
        .unwrap();
    editor.buffer.select_all();
    editor.insert(&"x".repeat(DOCUMENT_BYTES + 1));
    assert!(editor.error);
    assert_eq!(editor.raw(), doc);
    let common = "[future]\nshared=true\nitems=['old']\n[mcp_servers.chrome-mcp-server]\nstartup_timeout_sec=50";
    prefs
        .put_managed(item, common.into(), KeyChange::Keep)
        .unwrap();
    let folder = tempfile::tempdir()?;
    let file = folder.path().join("workspace.json");
    prefs.save(&file)?;
    let loaded = Settings::load(&file)?;
    let item = &loaded.providers[0];
    assert_eq!(
        item.preview_layer(&loaded, Layer::Source).unwrap().text,
        doc
    );
    let actual: toml::Table = toml::from_str(&item.preview(&loaded).unwrap()).unwrap();
    assert_eq!(actual["future"]["items"].as_array().unwrap().len(), 2);
    assert_eq!(actual["future"]["shared"].as_bool(), Some(true));
    assert_eq!(actual["future"]["rules"][0]["key"].as_str(), Some("keep"));
    assert_eq!(actual["profiles"]["work"]["model"].as_str(), Some("local"));
    let server = &actual["mcp_servers"]["chrome-mcp-server"];
    assert_eq!(server["startup_timeout_sec"].as_integer(), Some(50));
    assert_eq!(
        server["tools"]["chrome_navigate"]["approval_mode"].as_str(),
        Some("approve")
    );
    assert_eq!(
        server["tools"]["example_499"]["approval_mode"].as_str(),
        Some("approve")
    );
    assert!(actual.get("projects").is_none());
    assert!(actual.get("tui").is_none());
    Ok(())
}

#[test]
fn nested_credentials_or_invalid_syntax_leave_source_intact() {
    let mut prefs = Settings::default();
    let source = "[hooks.state]\nsaved=true\n[hooks.definitions]\ncustom=1\n[notice]\nhello=true\n";
    prefs.update_common(Tool::Codex, source.into()).unwrap();
    for invalid in [
        "[[future.rules]]\napi_key='private-example'",
        "[mcp_servers.local.env]\nSERVICE_TOKEN='private-example'",
        "[mcp_servers.local.http_headers]\nAuthorization='private-example'",
        "# sk-private-example\n[future]",
        "bad = [",
    ] {
        let error = prefs
            .update_common(Tool::Codex, invalid.into())
            .unwrap_err();
        assert!(!error.contains("private-example"));
        assert_eq!(prefs.common(Tool::Codex), source);
    }
    let preview = record(Tool::Codex).preview(&prefs).unwrap();
    let effective: toml::Table = toml::from_str(&preview).unwrap();
    assert!(!effective.contains_key("notice"));
    assert!(effective["hooks"].get("state").is_none());
    assert_eq!(
        effective["hooks"]["definitions"]["custom"].as_integer(),
        Some(1)
    );
}

#[test]
fn claude_config_keeps_custom_settings_without_overriding_launch_environment() {
    let mut prefs = Settings::default();
    for invalid in [
        r#"{"env":{"HOME":"tmp"}}"#,
        r#"{"env":{"ANTHROPIC_AUTH_TOKEN":"test"}}"#,
        r#"{"env":{"EXAMPLE":"first","Example":"second"}}"#,
    ] {
        assert!(prefs.update_common(Tool::Claude, invalid.into()).is_err());
    }
    let common = r#"{"env":{"EXAMPLE":"common"}}"#;
    prefs.update_common(Tool::Claude, common.into()).unwrap();
    let mut item = record(Tool::Claude);
    item.managed.as_mut().unwrap().document = r#"{"env":{"Example":"duplicate"}}"#.into();
    assert!(item.preview(&prefs).is_err());
    item.managed.as_mut().unwrap().document = r#"{"env":{"EXAMPLE":"custom"}}"#.into();
    let actual: serde_json::Value = serde_json::from_str(&item.preview(&prefs).unwrap()).unwrap();
    assert_eq!(actual["env"]["EXAMPLE"], "custom");
}

#[cfg(windows)]
#[test]
#[ignore = "requires local Codex; isolated CLI Home, synthetic Stop hook, no model submission"]
fn codex_rechecks_changed_hooks_but_not_saved_decisions() -> anyhow::Result<()> {
    use crate::terminal::{Runtime, Session};
    use std::time::{Duration, Instant};
    let temp = tempfile::tempdir()?;
    let home = temp.path().join(".codex");
    let cwd = temp.path().join("project");
    fs::create_dir(&home)?;
    fs::create_dir(&cwd)?;
    let base = format!(
        "check_for_update_on_startup=false\n[features]\nhooks=true\n[projects.'{}']\ntrust_level='trusted'\n",
        cwd.display()
    );
    fs::write(home.join("config.toml"), &base)?;
    let hooks = home.join("hooks.json");
    let fixture = r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"cmd.exe /D /C exit 0","timeout":5}]}]}}"#;
    fs::write(&hooks, fixture)?;
    let mut prefs = Settings::default();
    let mut item = record(Tool::Codex);
    let managed = item.managed.as_mut().unwrap();
    managed.base_url = "http://127.0.0.1:9/v1".into();
    managed.model = "gpt-5.4".into();
    prefs
        .put_managed(item, String::new(), KeyChange::Replace("synthetic"))
        .unwrap();
    let launch = |review: bool| -> anyhow::Result<_> {
        let runtime = Runtime {
            wsl: false,
            cmd_init: false,
            home: Some(temp.path().to_owned()),
            lang: Language::English,
            custom_shell: None,
            agent_key: None,
            connections: Default::default(),
            history: 1000,
            status: None,
        };
        let provider = LaunchProvider::capture(&prefs.providers[0], &prefs);
        let (session, _) = Session::spawn_project(
            &cwd,
            Tool::Codex,
            Some(provider),
            "--no-daemon",
            "",
            runtime,
        )?;
        let deadline = Instant::now() + Duration::from_secs(20);
        let prompt = "Hooks need review";
        let ready = "gpt-5.4 default";
        while !session.done() && Instant::now() < deadline {
            let screen = session.text();
            if screen.contains(prompt) || screen.contains(ready) {
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        std::thread::sleep(Duration::from_millis(600));
        let screen = session.text();
        assert!(
            screen.contains(if review { prompt } else { ready }),
            "{screen}"
        );
        assert_eq!(screen.contains(prompt), review);
        Ok(session.codex_profile.clone().unwrap())
    };
    let profile = launch(true)?;
    // 模拟此隔离 Home 中 Codex 先前对上述无副作用命令保存的决定；不操作审核界面。
    let mut saved = fs::read_to_string(&profile)?;
    saved.push_str(&format!(
        "\n[hooks.state.'{}:stop:0:0']\ntrusted_hash='sha256:151ae23c31531f4bb230c92bfe8889832109f958b68bddaf8106bdc38c2e65ab'\n",
        hooks.display()
    ));
    fs::write(&profile, saved)?;
    assert_eq!(launch(false)?, profile);
    fs::write(&hooks, fixture.replace("exit 0", "exit 1"))?;
    assert_eq!(launch(true)?, profile);
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, base);
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "requires a local Codex with profile-file support"]
fn codex_reads_long_profile_through_conpty() -> anyhow::Result<()> {
    use crate::terminal::{Runtime, Session};
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir()?;
    let home = dir.path().join(".codex");
    let project = dir.path().join("project");
    fs::create_dir(&home)?;
    fs::create_dir(&project)?;
    let base = "[tui]\nstatus_line = ['current-dir']\n";
    fs::write(home.join("config.toml"), base)?;
    let mut prefs = Settings::default();
    let mut item = record(Tool::Codex);
    item.managed.as_mut().unwrap().document = long_codex_source();
    prefs
        .put_managed(item, String::new(), KeyChange::Replace("test-only"))
        .unwrap();
    let file = dir.path().join("workspace.json");
    prefs.save(&file)?;
    let saved = Settings::load(&file)?;
    let plan = LaunchProvider::capture(&saved.providers[0], &saved);
    let runtime = Runtime {
        wsl: false,
        cmd_init: false,
        home: Some(dir.path().to_owned()),
        lang: Language::English,
        custom_shell: None,
        agent_key: None,
        connections: Default::default(),
        history: 1000,
        status: None,
    };
    let (session, _) = Session::spawn_project(
        &project,
        Tool::Codex,
        Some(plan),
        "mcp get chrome-mcp-server --json",
        "",
        runtime,
    )?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while !session.done() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    let output = session.text();
    assert_eq!(session.code(), Some(0), "{output}");
    assert!(
        output.contains("example-only") && output.contains("hello world"),
        "{output}"
    );
    assert_eq!(fs::read_to_string(home.join("config.toml"))?, base);
    let profile = session.codex_profile.as_ref().unwrap();
    assert!(profile.starts_with(&home));
    assert!(!fs::read_to_string(profile)?.contains("test-only"));
    Ok(())
}
