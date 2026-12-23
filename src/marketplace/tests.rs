use super::*;
use super::{detail::can_choose, listing::matches_search};

fn plugin() -> Manifest {
    serde_json::from_value(serde_json::json!({
        "id":"tool.demo","name":"示例插件","version":"1.9.0","apiVersion":1,
        "type":"declarative","target":"universal","entry":"main.json",
        "files":{"main.json":"0".repeat(64)}
    }))
    .expect("v1 compatibility")
}

#[test]
fn legacy_metadata_and_multilingual_search() {
    let mut m = plugin();
    assert_eq!(category(&m), "other");
    assert!(matches_search(&m, "示例 tool"));
    m.meta.category = "development".to_string();
    m.meta.author = "Author".to_string();
    m.meta.keywords.push("Query".to_string());
    assert_eq!(category(&m), "development");
    assert!(matches_search(&m, "author 插件 query"));
    assert!(!matches_search(&m, "author 插件 another"));
}

#[test]
fn catalog_choices_include_older_releases_only_for_first_install() {
    let current = plugin();
    let mut candidate = current.clone();
    candidate.version = "1.8.0".into();
    assert!(can_choose(None, &candidate));
    assert!(!can_choose(Some(&current), &candidate));
    candidate.version = "1.9.0+other".into();
    assert!(!can_choose(Some(&current), &candidate));
    candidate.version = "1.10.0".into();
    assert!(can_choose(Some(&current), &candidate));
    candidate.kind = crate::plugins::Kind::Native;
    assert!(!can_choose(Some(&current), &candidate));
}

#[test]
fn escape_closes_only_innermost_prompt_then_restores_search() {
    let mut state = Market {
        focused: true,
        page: 2,
        category: "system",
        ..Default::default()
    };
    state.search.insert("test", 80);
    state.select("one");
    assert!(!state.focused);
    state.rollback = Some(("2.0.0".into(), "1.0.0".into()));
    assert!(state.back());
    assert_eq!(state.detail.as_deref(), Some("one"));
    assert!(state.back());
    assert!(!state.back());
    assert_eq!(state.page, 2);
    assert_eq!(state.search.query, "test");
    state.open_installed();
    assert!(state.tab == Tab::Installed && state.search.query.is_empty());
    state.open_explore();
    assert!(state.tab == Tab::Explore && state.category.is_empty());
}
