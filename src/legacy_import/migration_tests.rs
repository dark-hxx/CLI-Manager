use super::{
    tests::{create_fixture, full_schema},
    *,
};
use serde_json::json;

#[test]
fn existing_workspace_can_apply_settings_and_merge_scoped_data() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let data = create_fixture(
        tmp.path(),
        &format!(
            "{0}
        INSERT INTO projects(id,name,path) VALUES ('a','A','{1}'),('b','B','{1}');
        CREATE TABLE model_prices(model TEXT, input_per_1m REAL,output_per_1m REAL,cache_read_per_1m REAL,cache_creation_per_1m REAL);
        INSERT INTO model_prices VALUES ('qa-model',1.5,2,1e-7,0),('bad',-1,0,0,0);",
            full_schema(),
            tmp.path().display().to_string().replace('\'', "''")
        ),
    );
    let settings = json!({
        "language":"en-US","theme":"light","uiTextColor":"#012345","fontSize":21,"fontFamily":"Consolas,monospace",
        "terminalThemeName":"githubDark","terminalTextColor":"#abc123","terminalScrollbackRows":17500,
        "confirmBeforeClosingTerminalTab":true,"terminalTabHoverInfoEnabled":false,
        "terminalLayoutLocked":true,"terminalPaneMarker":{"enabled":true,"style":"full","doneColor":"#114477"},
        "terminalPanelWidths":{"files":378},"workspaceLayout":{"projectSidebarSide":"right","workspanTabBarPosition":"bottom"},
        "historyDetailSortDirections":{"changes":"descending","timeline":"descending"},
        "keyboardShortcuts":{"newTerminal":"Ctrl+Shift+J","closeTerminal":"Ctrl+C","prevTab":"Alt+ArrowRight","nextTab":"Alt+ArrowLeft"},
        "terminalNewlineShortcut":"Ctrl+Enter","terminalStatusBarOrder":["gpu","todayTokens","gpu"],"terminalStatusBarVisibility":{"gpu":true},
        "terminalStatsCardOrder":["todayUsage","session"],"terminalStatsCardVisibility":{"session":false},
        "terminalToolbarVisibility":{"files":false},"systemResourceCardOrder":["processes","disk"],
        "hookPopupAutoCloseSeconds":31,"taskbarAttentionMode":"untilFocused","systemNotificationEvents":{"Stop":false},
        "fileExplorerIgnoredPaths":{"a":["build","../outside","build"],"b":["logs"]},"terminalInputSuggestionApiKey":"excluded-secret"
    });
    fs::write(data.join(SETTINGS_FILE), settings.to_string())?;
    let mut prefs = Settings::default();
    prefs.select(tmp.path().join("other"));
    let plan = load_plan(&data).unwrap();
    let (kept, report) = plan.apply(&prefs, false).unwrap();
    assert_eq!(kept.font_size, prefs.font_size);
    assert_eq!((report.ignored_added, report.prices_added), (2, 1));
    let (updated, report) = plan.apply(&kept, true).unwrap();
    assert_eq!(report.projects_added, 0);
    assert_eq!(report.skipped_preferences, 1);
    assert_eq!(report.skipped_invalid, 1);
    assert_eq!(updated.lang, Language::English);
    assert!(
        updated.light
            && updated.workspace_layout.sidebar_right
            && updated.workspace_layout.tabs_bottom
    );
    assert_eq!(updated.panel_widths.files, 378);
    assert_eq!(updated.font_size, 21);
    assert_eq!(updated.appearance.scrollback(), 17500);
    assert_eq!(
        updated.appearance.terminal_palette(true).foreground,
        0xabc123
    );
    assert!(
        updated.appearance.terminal.confirm_tab_close && !updated.appearance.terminal.tab_hover
    );
    assert!(updated.appearance.splits.locked && updated.appearance.splits.full_border);
    assert_eq!(updated.appearance.splits.done_color, 0x114477);
    assert_eq!(updated.history_descending, 36);
    assert_eq!(updated.appearance.info_items().next(), Some(22));
    let serialized = serde_json::to_string(&updated)?;
    assert!(!serialized.contains("excluded-secret"));
    let json = serde_json::to_value(&updated)?;
    let a = &json["appearance"];
    assert_eq!(a["key_options"]["bindings"]["t"], "j");
    assert_eq!(a["key_options"]["bindings"]["prev"], "alt-right");
    assert_eq!(a["key_options"]["newline"], "Ctrl");
    assert_eq!(a["sidebar"]["stats"][0][0], 2);
    assert_eq!(a["sidebar"]["stats"][1][1], false);
    assert_eq!(a["sidebar"]["resources"][0][0], 6);
    assert_eq!(a["notifications"]["seconds"], 31);
    assert_eq!(a["notifications"]["finished"], false);
    assert_eq!(
        json["pricing"]["qa-model"]["usd_e8"],
        json!([150000000, 200000000, 10, 0])
    );
    assert_eq!(
        json["file_ignored"][updated.projects[1].id.to_string()],
        json!(["build"])
    );
    assert_eq!(
        json["file_ignored"][updated.projects[2].id.to_string()],
        json!(["logs"])
    );
    let reloaded = Settings::from_bytes(serialized.as_bytes())?;
    let (_, again) = plan.apply(&reloaded, true).unwrap();
    assert_eq!((again.prices_added, again.ignored_added), (0, 0));
    Ok(())
}

#[cfg(windows)]
#[test]
fn provider_keys_proxy_and_notifications_are_protected_after_import() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let data = create_fixture(
        tmp.path(),
        &format!(
            r#"{}
        ALTER TABLE projects ADD COLUMN provider_overrides TEXT;
        ALTER TABLE projects ADD COLUMN proxy_config TEXT;
        INSERT INTO projects(id,name,path,cli_tool,provider_overrides,proxy_config) VALUES ('a','A','{}','codex',
        '{{"codex":{{"source":"cli-manager","appType":"codex","schemaVersion":2,"providerId":"one"}}}}',
        '{{"mode":"custom","url":"http://name:proxy-private@127.0.0.1:8080"}}');"#,
            full_schema(),
            tmp.path().display().to_string().replace('\'', "''")
        ),
    );
    crate::sqlite::execute_batch_for_test(
        &data.join("providers.db"),
        r#"
        CREATE TABLE providers(id TEXT, app_type TEXT, name TEXT,settings_config TEXT,is_current INTEGER);
        INSERT INTO providers VALUES ('one','codex','Test','{"config":"model = \"gpt-test\"\nmodel_provider = \"test\"\n[model_providers.test]\nbase_url = \"https://example.test/v1\""}',1),
          ('two','claude','Test','{"env":{"ANTHROPIC_MODEL":"sonnet","ANTHROPIC_AUTH_TOKEN":"claude-private","ANTHROPIC_BASE_URL":"https://example.test"}}',0),
          ('three','claude','Clim','{"env":{"ANTHROPIC_MODEL":"deepseek-test","ANTHROPIC_AUTH_TOKEN":"claude-private","ANTHROPIC_BASE_URL":"https://example.test"}}',1),
          ('bad','codex','Bad','{"base_url":"http://plain.example.test"}',0),
          ('broken','claude','Broken','[]',0);
        CREATE TABLE provider_api_keys(provider_id TEXT,app_type TEXT,label TEXT,api_key TEXT,enabled INTEGER,is_active INTEGER,sort_index INTEGER);
        INSERT INTO provider_api_keys VALUES ('one','codex','secondary','spare-private',0,0,1),('one','codex','main','codex-private',1,1,0);
        CREATE TABLE settings(key TEXT,value TEXT);
        INSERT INTO settings VALUES ('common_config_codex','model_reasoning_effort = "high"');
    "#,
    )?;
    fs::write(data.join(SETTINGS_FILE),json!({
        "historySmartTitle":{"enabled":true,"enabledAt":1700000000000_i64,"providerAppType":"codex","providerId":"one","modelId":"gpt-test","customPrompt":"Name it"},
        "proxySettings":{"globalEnabled":true,"globalUrl":"http://qa:proxy-private@localhost:8000","agents":{"codex":{"mode":"direct"}}},
        "thirdPartyHookTargets":[{"id":"d9c80f9a-a640-4a06-8b3c-69a912dd2039","provider":"telegram","name":"qa","enabled":false,"config":{"botToken":"1:hook-private","chatId":"123"}}]
    }).to_string())?;
    let plan = load_plan(&data).unwrap();
    let (prefs, summary) = plan.apply(&Settings::default(), true).unwrap();
    assert_eq!(
        (
            summary.providers_added,
            summary.keys_added,
            summary.skipped_providers
        ),
        (3, 4, 2)
    );
    assert_eq!(summary.skipped_preferences, 0);
    assert_eq!(prefs.codex_default, None);
    assert_eq!(prefs.claude_default, None);
    assert!(prefs.providers.iter().any(|item| item.name == "Clim"));
    assert!(summary.auto_naming);
    assert!(prefs.codex_common.contains("high"));
    let raw = serde_json::to_string(&prefs)?;
    assert!(!raw.contains("-private"));
    assert!(raw.contains("d9c80f9a-a640-4a06-8b3c-69a912dd2039"));
    let loaded = Settings::from_bytes(raw.as_bytes())?;
    let naming = serde_json::to_value(&loaded.history_naming)?;
    assert_eq!(naming["enabled_at"], 1700000000000_i64);
    assert_eq!(naming["prompt"], "Name it");
    assert_eq!(
        loaded.history_naming.provider,
        loaded
            .providers
            .iter()
            .find(|item| item.name == "Test" && item.tool == Tool::Codex)
            .map(|item| item.id)
    );
    let mut existing_default = prefs.clone();
    existing_default.codex_default = loaded
        .providers
        .iter()
        .find(|item| item.name == "Test" && item.tool == Tool::Codex)
        .map(|item| item.id);
    existing_default.claude_default = loaded
        .providers
        .iter()
        .find(|item| item.name == "Clim" && item.tool == Tool::Claude)
        .map(|item| item.id);
    let codex_default = existing_default.codex_default;
    let claude_default = existing_default.claude_default;
    let (kept, _) = plan.apply(&existing_default, true).unwrap();
    assert_eq!(kept.codex_default, codex_default);
    assert_eq!(kept.claude_default, claude_default);
    assert!(kept.codex_common.contains("high"));
    assert!(matches!(
        loaded.projects[0].proxy,
        crate::connections::ProjectProxy::Custom(_)
    ));
    assert_eq!(loaded.projects[0].codex, Some(loaded.providers[0].id));
    assert_eq!(loaded.codex_default, None);
    for item in &loaded.providers {
        let managed = item.managed.as_ref().unwrap();
        assert!(managed.unlock(item.tool)?.as_str() == format!("{}-private", item.tool.command()));
    }
    let (_, again) = plan.apply(&loaded, true).unwrap();
    assert_eq!(
        (
            again.providers_added,
            again.keys_added,
            again.projects_added
        ),
        (0, 0, 0)
    );
    Ok(())
}

#[test]
fn five_projects_in_one_directory_survive_partial_import_and_restart() {
    let temp = tempfile::tempdir().unwrap();
    let data = create_fixture(
        temp.path(),
        &format!(
            "{} INSERT INTO groups VALUES ('g','CLI-M','',0,'{}');
         INSERT INTO projects(id,name,path_mode,group_id,cli_tool,sort_order) VALUES
         ('a','CLI','inherit','g','codex',1), ('b','CLI','inherit','g','claude',2),
         ('c','CLI','inherit','g','codex',3), ('d','D','inherit','g','pi',4),
         ('e','E','inherit','g','kimi',5);
         INSERT INTO command_templates VALUES ('t1','a','A','echo a','',1),
         ('t2','b','B','echo b','',2), ('t3','c','C','echo c','',3);",
            full_schema(),
            temp.path().display().to_string().replace('\'', "''")
        ),
    );
    let plan = load_plan(&data).unwrap();
    assert_eq!(
        plan.apply(&Settings::default(), true)
            .unwrap()
            .1
            .projects_added,
        5
    );
    let mut partial = Settings::default();
    let group = partial.create_folder("CLI-M".into(), None).unwrap();
    let first = partial.select(temp.path().to_owned());
    let existing = partial.project_mut(first).unwrap();
    existing.name = "CLI".into();
    existing.parent = Some(group);
    existing.tool = Some(Tool::Codex);
    let (mut merged, report) = plan.apply(&partial, true).unwrap();
    assert_eq!((report.projects_existing, report.projects_added), (1, 4));
    assert_eq!(merged.project_ids_in(group).len(), 5);
    assert_eq!(merged.templates[0].project, Some(first));
    for (template, project) in merged.templates.iter().zip(&merged.projects) {
        assert_eq!(template.project, Some(project.id));
    }
    merged.projects[2].name = "已改名".into();
    let file = temp.path().join("workspace.json");
    merged.save(&file).unwrap();
    let restored = Settings::load(&file).unwrap();
    let (again, report) = plan.apply(&restored, true).unwrap();
    assert_eq!((report.projects_added, report.templates_added), (0, 0));
    assert_eq!(again.order, merged.order);
    assert_eq!(again.projects.len(), 5);
}
