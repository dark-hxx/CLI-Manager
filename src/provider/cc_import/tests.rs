use super::*;
use crate::sqlite::execute_batch_for_test as sql;

fn fixture(path: &Path) {
    sql(
        path,
        r#"
CREATE TABLE providers(id TEXT, app_type TEXT, name TEXT, settings_config TEXT, sort_index INTEGER, meta TEXT);
INSERT INTO providers VALUES
('same','claude-code','Cloud','{"env":{"ANTHROPIC_BASE_URL":"https://agent.invalid","ANTHROPIC_API_KEY":"private-claude-test","ANTHROPIC_MODEL":"sample"}}',2,'{"enabled":false}'),
('same','codex','Gateway','{"auth":{"OPENAI_API_KEY":"private-fallback"},"config":"model_provider=\"relay\"\nmodel=\"sample\"\n[model_providers.relay]\nbase_url=\"http://relay.invalid/v1\""}',1,NULL),
('other','codex','gateway','{"base_url":"https://other.invalid"}',3,NULL),
('unsupported','grok','Grok','{}',4,NULL),
('sensitive','claude','Bad','{"env":{"ANTHROPIC_BASE_URL":"https://agent.invalid","OTHER_TOKEN":"private-dependency"}}',5,NULL);
CREATE TABLE provider_api_keys(provider_id TEXT,app_type TEXT,label TEXT,api_key TEXT,sort_index INTEGER,enabled INTEGER,is_active INTEGER);
INSERT INTO provider_api_keys VALUES
('same','codex','Main','private-test-2',2,1,1),
('same','codex','Main','private-test-1',1,1,0);
CREATE TABLE settings(key TEXT, value TEXT);
INSERT INTO settings VALUES ('common_config_codex','model_reasoning_effort="high"'),('common_config_claude','{"env":{"ANTHROPIC_AUTH_TOKEN":"private-common"}}');
"#,
    )
    .unwrap();
}

#[test]
fn preview_is_read_only_and_selection_does_not_select_keys_or_siblings() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cc-switch.db");
    fixture(&path);
    let bytes = std::fs::read(&path).unwrap();
    let mut settings = Settings::default();
    let preview = inspect(&path, &settings).unwrap();
    assert_eq!((preview.items.len(), preview.skipped), (3, 4));
    let gateway = &preview.items[0];
    assert_eq!(gateway.endpoint, "http://relay.invalid/v1");
    assert!(gateway.http && gateway.keys == 2);
    assert_eq!(preview.items[1].keys, 1);
    assert!(preview.items[2].common);
    assert!(settings.providers.is_empty());
    apply(&preview, &[1], false, &mut settings).unwrap();
    assert_eq!(settings.providers.len(), 1);
    let item = &settings.providers[0];
    assert_eq!(item.name, "Cloud");
    let managed = item.managed.as_ref().unwrap();
    assert!(managed.keys.is_empty() && !managed.claude_token);
    assert!(!settings.provider_enabled(item.id));
    assert!(settings.common(Tool::Codex).is_empty());
    assert!(
        !serde_json::to_string(&settings)
            .unwrap()
            .contains("private-")
    );
    assert!(apply(&preview, &[1], false, &mut settings).is_err());
    let again = inspect(&path, &settings).unwrap();
    assert_eq!(again.items.len(), 2);
    apply(&again, &[1], false, &mut settings).unwrap();
    assert_eq!(
        settings.common(Tool::Codex),
        "model_reasoning_effort=\"high\""
    );
    assert!(
        inspect(&path, &settings)
            .unwrap()
            .items
            .iter()
            .all(|i| !i.common)
    );
    assert_eq!(bytes, std::fs::read(&path).unwrap());
}

#[test]
fn selected_codex_static_key_is_separated_without_crossing_addresses() {
    let config = "model_provider='relay'\n[model_providers.relay]\nbase_url='https://example.invalid'\nexperimental_bearer_token='mock-static'";
    let mut raw = serde_json::json!({"config":config}).to_string();
    let (keys, _) = split_credentials(&mut raw, Tool::Codex).unwrap();
    assert_eq!(keys.len(), 1);
    assert!(!raw.contains("mock-static"));
    assert!(!raw.contains("experimental_bearer_token"));
    let mut bad =
        serde_json::json!({"config":config,"base_url":"https://other.invalid"}).to_string();
    assert!(split_credentials(&mut bad, Tool::Codex).is_none());
}

#[test]
fn ambiguous_provider_id_never_adopts_another_endpoints_key() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cc-switch.db");
    sql(
        &path,
        r#"
CREATE TABLE providers(id, app_type, name, settings_config);
INSERT INTO providers VALUES
('one','codex','first','{"base_url":"https://a.invalid"}'),
('one','codex','second','{"base_url":"https://b.invalid"}');
CREATE TABLE provider_api_keys(provider_id,app_type,api_key);
INSERT INTO provider_api_keys VALUES ('one','codex','private-value');
"#,
    )
    .unwrap();
    let preview = inspect(&path, &Settings::default()).unwrap();
    assert!(preview.items.is_empty());
    assert_eq!(preview.skipped, 2);
}

#[test]
fn source_edit_or_stale_selection_cannot_partially_commit() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cc-switch.db");
    fixture(&path);
    let mut settings = Settings::default();
    let preview = inspect(&path, &settings).unwrap();
    for indices in [&[][..], &[0, 0], &[0, 20]] {
        assert!(apply(&preview, indices, false, &mut settings).is_err());
    }
    sql(
        &path,
        "UPDATE provider_api_keys SET api_key='private-changed' WHERE is_active=1",
    )
    .unwrap();
    assert!(apply(&preview, &[0, 1], true, &mut settings).is_err());
    assert!(settings.providers.is_empty());
    let bad = temp.path().join("bad.db");
    sql(&bad, "CREATE VIEW providers AS SELECT 1 AS id").unwrap();
    assert!(inspect(&bad, &settings).is_err());
    assert!(inspect(&temp.path().join("missing.db"), &settings).is_err());
    assert!(!temp.path().join("missing.db").exists());
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
#[cfg_attr(target_os = "macos", ignore = "requires an isolated test Keychain")]
fn encrypted_selection_keeps_order_active_key_and_cli_boundaries() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("cc-switch.db");
    fixture(&path);
    let mut settings = Settings::default();
    let preview = inspect(&path, &settings).unwrap();
    apply(&preview, &[0, 1], true, &mut settings).unwrap();
    let bytes = serde_json::to_vec(&settings).unwrap();
    assert!(!std::str::from_utf8(&bytes).unwrap().contains("private-"));
    let saved = Settings::from_bytes(&bytes).unwrap();
    let first = saved.providers[0].managed.as_ref().unwrap();
    assert!(first.allow_http);
    assert_eq!(first.keys[1].label, "Main (2)");
    assert_eq!(
        first.unlock(Tool::Codex).unwrap().as_str(),
        "private-test-2"
    );
    assert!(first.unlock(Tool::Claude).is_err());
    assert_eq!(
        saved.providers[1]
            .managed
            .as_ref()
            .unwrap()
            .unlock(Tool::Claude)
            .unwrap()
            .as_str(),
        "private-claude-test"
    );
    assert!(saved.default_provider(Tool::Codex).is_none());
    assert!(saved.projects.is_empty());
}
