use super::*;
use crate::model::Settings;
use std::fs;

const LANG: Language = Language::Chinese;
const URL: &str = "socks5h://127.0.0.1:9000";

#[test]
fn disabled_global_can_store_bypass_before_endpoint() {
    let mut data = Connections::default();
    let mut page = ProxyPage::new(&data, LANG);
    page.global.endpoint.load_pending_bypass(".internal");
    page.apply(&mut data, None, None, LANG).unwrap();
    let saved = serde_json::to_vec(&data).unwrap();
    let mut data: Connections = serde_json::from_slice(&saved).unwrap();
    let mut page = ProxyPage::new(&data, LANG);
    assert_eq!(page.global.endpoint.bypass(), ".internal");
    assert!(page.apply(&mut data, None, Some(true), LANG).is_err());
    assert!(!data.global_enabled());
}

#[test]
fn empty_toggle_is_atomic_and_saving_disabled_retains_address() {
    let mut data = Connections::default();
    let mut page = ProxyPage::new(&data, LANG);
    assert_eq!(page.selected, Tool::Claude);
    assert!(page.apply(&mut data, None, Some(true), LANG).is_err());
    assert!(!data.global_enabled());
    let rule = Proxy::custom(URL, ".internal", LANG).unwrap();
    page.global
        .endpoint
        .copy_from(&Endpoint::from_rule(&rule, LANG).unwrap());
    page.apply(&mut data, None, None, LANG).unwrap();
    assert!(!page.global.dirty(data.rule(None)) && !data.global_enabled());
    page.apply(&mut data, None, Some(true), LANG).unwrap();
    assert!(data.global_enabled());
    page.global.endpoint.copy_from(&Endpoint::default());
    page.apply(&mut data, None, Some(false), LANG).unwrap();
    assert!(!data.global_enabled());
    assert_eq!(data.rule(None).full_url(LANG).unwrap().as_str(), URL);
    assert_eq!(data.rule(None).bypass(), ".internal");
}

#[test]
fn copy_is_a_draft_until_saved_and_filter_includes_pending_overrides() {
    let mut data = Connections::default();
    data.set_global(false, Proxy::custom(URL, ".internal", LANG).unwrap());
    data.set_agent(Tool::Codex, Proxy::Direct);
    let mut page = ProxyPage::new(&data, LANG);
    assert_eq!(page.selected, Tool::Codex);
    let qwen = Some(Tool::Qwen);
    page.select(Tool::Qwen);
    page.copy_menu(qwen);
    assert_eq!(
        page.menu.as_ref().unwrap().sources,
        [(None, URL.to_string(), false)]
    );
    assert_eq!(page.copy_choice(0), Some(None));
    assert!(matches!(data.rule(qwen), Proxy::Inherit));
    page.overrides = true;
    page.select(Tool::Claude);
    let visible: Vec<_> = page
        .agents
        .iter()
        .filter(|(t, d)| page.visible(*t, d, &data))
        .map(|(t, _)| *t)
        .collect();
    assert_eq!(visible, [Tool::Claude, Tool::Codex, Tool::Qwen]);
    page.copy_menu(None);
    assert_eq!(
        page.menu.as_ref().unwrap().sources,
        [(qwen, URL.to_string(), false)]
    );
    page.reset(qwen, &data, LANG);
    assert!(!page.draft(qwen).unwrap().dirty(data.rule(qwen)));
    page.select(Tool::Qwen);
    page.copy_menu(qwen);
    page.copy_choice(0);
    page.apply(&mut data, qwen, None, LANG).unwrap();
    assert_eq!(data.rule(qwen).bypass(), ".internal");
    page.draft_mut(qwen).unwrap().mode = Mode::Direct;
    page.apply(&mut data, qwen, None, LANG).unwrap();
    assert!(matches!(data.rule(qwen), Proxy::Direct));
    page.draft_mut(qwen).unwrap().mode = Mode::Inherit;
    page.apply(&mut data, qwen, None, LANG).unwrap();
    assert!(matches!(data.rule(qwen), Proxy::Inherit));
    page.copy_menu(None);
    assert!(page.menu.unwrap().sources.is_empty());
}

#[test]
fn version_nine_backup_is_exact_and_new_rules_survive_reload() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("workspace.json");
    let mut raw = serde_json::to_value(Settings::default())?;
    raw["version"] = 9.into();
    raw["connections"] =
        serde_json::json!({"global":{"Custom":{"url":URL,"bypass":""}},"cli":{"codex":"Direct"}});
    let original = serde_json::to_vec(&raw)?;
    fs::write(&path, &original)?;
    let mut prefs = Settings::load(&path)?;
    let data = &mut prefs.connections;
    assert!(data.global_enabled());
    let mut page = ProxyPage::new(data, LANG);
    page.apply(data, None, Some(false), LANG).unwrap();
    page.copy_menu(Some(Tool::DeepSeek));
    page.copy_choice(0);
    page.apply(data, Some(Tool::DeepSeek), None, LANG).unwrap();
    prefs.save(&path)?;
    let loaded = Settings::load(&path)?;
    assert!(!loaded.connections.global_enabled());
    assert!(matches!(
        loaded.connections.rule(Some(Tool::Codex)),
        Proxy::Direct
    ));
    assert_eq!(
        loaded
            .connections
            .rule(Some(Tool::DeepSeek))
            .full_url(LANG)
            .unwrap()
            .as_str(),
        URL
    );
    assert_eq!(fs::read(dir.path().join("workspace.v9.json"))?, original);
    Ok(())
}

#[cfg(windows)]
#[test]
fn copy_menu_hides_credentials_but_copy_keeps_them_and_invalid_ciphertext_blocks_save() {
    let mut data = Connections::default();
    let raw = "https://test:example@localhost:9999";
    data.set_global(false, Proxy::custom(raw, "", LANG).unwrap());
    let mut page = ProxyPage::new(&data, LANG);
    let target = Some(Tool::Claude);
    page.copy_menu(target);
    assert_eq!(
        page.menu.as_ref().unwrap().sources,
        [(None, "https://localhost:9999".into(), true)]
    );
    page.copy_choice(0);
    page.apply(&mut data, target, None, LANG).unwrap();
    assert_eq!(data.rule(target).full_url(LANG).unwrap().as_str(), raw);
    let Proxy::Custom { auth, .. } = &mut data.global else {
        panic!()
    };
    auth[0] ^= 1;
    let mut page = ProxyPage::new(&data, LANG);
    assert!(page.expanded && page.global.locked);
    let before = serde_json::to_string(&data).unwrap();
    assert!(page.apply(&mut data, None, None, LANG).is_err());
    assert_eq!(serde_json::to_string(&data).unwrap(), before);
}
