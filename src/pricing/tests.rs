use super::*;
use crate::{
    model::{Provider, Tool},
    provider::Managed,
};
use Language::English;

#[test]
fn fixed_point_four_buckets_retain_fractional_cents() {
    let rates = Rates::parse(["2.50", "10", ".25", "3.125"]).unwrap();
    assert_eq!(rates.labels(), ["2.5", "10", "0.25", "3.125"]);
    assert_eq!(rates.estimate([1000, 100, 200, 8]), "0.003575");
    assert_eq!(rates.estimate([0; 4]), "0");
    let low = Rates::parse(["0.00000001"; 4]).unwrap();
    assert_eq!(low.estimate([0, 1, 0, 0]), "0.00000000000001");
    let high = Rates::parse(["1000000"; 4]).unwrap();
    assert_eq!(
        high.estimate([u64::MAX; 4]),
        (u128::from(u64::MAX) * 4).to_string()
    );
    for invalid in [
        "",
        "-1",
        "1e6",
        ".",
        "1..1",
        "NaN",
        "0.000000001",
        "1000000.00000001",
        "18446744073709551615",
    ] {
        assert_eq!(parse_rate(invalid), None, "{invalid}");
    }
}

#[test]
fn mapped_provider_names_are_searchable_without_double_counting_aliases() {
    let provider = |id, model: &str| Provider {
        id,
        name: format!("Provider {id}"),
        tool: Tool::Codex,
        managed: Some(Managed {
            model: model.into(),
            mapping: r#"{"alias":"vendor/a","other":"vendor/b"}"#.into(),
            ..Default::default()
        }),
        target: String::new(),
    };
    let mut legacy = provider(3, "unknown");
    legacy.managed = None;
    let mut prefs = Settings::default();
    prefs
        .providers
        .extend([provider(1, "alias"), provider(2, "vendor/b"), legacy]);
    prefs
        .pricing
        .0
        .insert("vendor/a".into(), Rates::parse(["0"; 4]).unwrap());
    let mut editor = PriceEditor {
        search: Line::from_text("ALIAS".into()),
        ..Default::default()
    };
    let (matches, total) = editor.discover(&prefs, Filter::Saved);
    assert_eq!(total, 2);
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].id, "vendor/a");
    assert!(matches[0].source.contains("Provider 1"));
    assert!(matches[0].source.contains("Provider 2"));
    editor.search = Line::default();
    let (missing, _) = editor.discover(&prefs, Filter::Missing);
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].id, "vendor/b");
    prefs
        .pricing
        .apply(&Screen::Delete("vendor/a".into()), English)
        .unwrap();
    assert_eq!(editor.discover(&prefs, Filter::Missing).0.len(), 2);
}

#[test]
fn paste_is_preview_only_and_errors_never_apply_partial_rows() {
    let mut prices = Pricing::default();
    let valid = "\u{feff}model,input,output,cache_read,cache_write\r\nvendor/a,1.25,5,0,0\r\n中文\t2\t10\t0.12\t0.5";
    let preview = prices.preview(valid, English).unwrap();
    assert!(prices.0.is_empty());
    prices.apply(&Screen::Import(preview), English).unwrap();
    assert!(prices.valid());
    for invalid in ["x,1,2,0", "x,1,2,0,0,0", "x,1,-2,0,0", "vendor/a,2,3,1,0"] {
        let text = format!("vendor/a,10,20,0,0\n{invalid}");
        assert!(
            prices
                .preview(&text, English)
                .unwrap_err()
                .contains("Line 2")
        );
    }
    assert_eq!(prices.0["vendor/a"].labels()[0], "1.25");
    let encoded = serde_json::to_string(&prices).unwrap();
    let mut decoded: Pricing = serde_json::from_str(&encoded).unwrap();
    assert_eq!(decoded.0, prices.0);
    decoded.0.get_mut("中文").unwrap().usd_e8[0] = MAX_RATE + 1;
    assert!(!decoded.valid());
}

#[test]
fn amounts_show_three_decimals_and_never_round_a_charge_to_zero() {
    for (value, shown) in [
        (0, "$0.000"),
        (1, "<$0.001"),
        (99_999_999_999, "<$0.001"),
        (100_000_000_000, "$0.001"),
        (149_999_999_999, "$0.001"),
        (150_000_000_000, "$0.002"),
        (99_950_000_000_000, "$1.000"),
        (919_972_180_000_000, "$9.200"),
        (4_036_000_000_000_000, "$40.360"),
        (123_456_789_000_000_000, "$1234.568"),
    ] {
        assert_eq!(Pricing::format_usd_e14(value), shown, "{value}");
    }
}

#[test]
fn editing_preserves_other_prices_and_never_persists_test_counts() {
    let mut prices = Pricing::default();
    let draft = Draft {
        model: Line::from_text("vendor/a".into()),
        rates: ["2", "8", "0", "0"].map(|v| Line::from_text(v.into())),
        tokens: ["1250", "0", "0", "0"].map(|v| Line::from_text(v.into())),
        ..Default::default()
    };
    assert_eq!(draft.estimate(), Some(250_000_000_000));
    let screen = Screen::Edit(Box::new(draft));
    prices.apply(&screen, English).unwrap();
    assert!(prices.apply(&screen, English).is_err());
    let mut editor = PriceEditor::default();
    editor.open("vendor/a".into(), Some(prices.0["vendor/a"].clone()));
    let Screen::Edit(d) = &mut editor.screen else {
        panic!()
    };
    assert_eq!(d.estimate(), Some(0));
    d.tokens[0] = Line::from_text("-3".into());
    assert_eq!(d.estimate(), None);
    d.rates[0] = Line::from_text("5".into());
    prices.apply(&editor.screen, English).unwrap();
    assert_eq!(prices.0["vendor/a"].labels()[0], "5");
}

#[test]
fn history_matches_require_review_and_apply_only_the_filtered_snapshot() {
    let mut prefs = Settings::default();
    let rate = Rates::parse(["1", "3.5", "0.5", "0.25"]).unwrap();
    let other = Rates::parse(["2", "0", "0", "0"]).unwrap();
    prefs.pricing.0.insert("one/gpt-5.2".into(), rate.clone());
    prefs.pricing.0.insert("two/gpt-5.2".into(), other);
    prefs.pricing.0.insert("opus".into(), rate);
    let model = "GPT-5-2-2026-11-24";
    let rows = BTreeMap::from([
        (model.to_owned(), [1000, 100, 10, 5]),
        ("opus-latest".into(), [60, 0, 0, 0]),
        ("gpt-5-2-mini".into(), [20, 0, 0, 0]),
        (String::new(), [1, 0, 0, 0]),
    ]);
    let mut editor = PriceEditor {
        history: Some(History {
            rows: rows.clone(),
            partial: false,
        }),
        ..Default::default()
    };
    editor.match_prices(&prefs);
    assert_eq!(editor.candidates.len(), 2);
    assert_eq!(editor.candidates[model].items.len(), 2);
    assert_eq!(prefs.pricing.usage_cost(&rows), (None, 4));
    editor.candidates.get_mut(model).unwrap().selected = 1;
    editor.open(model.into(), None);
    let Screen::Edit(draft) = &editor.screen else {
        panic!()
    };
    assert_eq!(draft.estimate(), Some(200_000_000_000));
    assert_eq!(draft.suggested.as_deref(), Some("two/gpt-5.2"));
    editor.close_screen();
    editor.search = Line::from_text("gpt".into());
    editor.preview_matches(&prefs);
    assert!(prefs.pricing.model_cost(model, rows[model]).is_none());
    prefs.pricing.apply(&editor.screen, English).unwrap();
    assert_eq!(prefs.pricing.usage_cost(&rows), (Some(200_000_000_000), 3));
    assert!(!prefs.pricing.0.contains_key("opus-latest"));
    editor.blur();
    assert!(editor.history.is_none() && editor.candidates.is_empty());
}

#[test]
fn editing_cannot_rename_or_replace_a_different_id() {
    let mut prefs = Pricing::default();
    let value = Rates::parse(["1"; 4]).unwrap();
    prefs.0.insert("stable".into(), value.clone());
    let mut editor = PriceEditor::default();
    editor.open("stable".into(), Some(value));
    let Screen::Edit(draft) = &mut editor.screen else {
        panic!()
    };
    draft.model.query = "renamed".into();
    assert!(prefs.apply(&editor.screen, English).is_err());
    assert_eq!(prefs.model_names().collect::<Vec<_>>(), ["stable"]);
}

#[test]
fn explicit_history_scan_supplies_usage_counts_without_saving_messages() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let logs = dir.path().join("sessions");
    std::fs::create_dir(&logs)?;
    let logs_data = [
        serde_json::json!({"type":"session_meta","payload":{"cwd":dir.path()}}),
        serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":"synthetic-message"}}),
        serde_json::json!({"type":"turn_context","payload":{"model":"local/model-x"}}),
        serde_json::json!({"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{
            "input_tokens":24,"cached_input_tokens":10,"output_tokens":3
        }}}}),
    ];
    std::fs::write(
        logs.join("rollout-test.jsonl"),
        logs_data.map(|v| v.to_string()).join("\n"),
    )?;
    let sources: crate::session_history::Sources =
        serde_json::from_value(serde_json::json!({"codex":logs}))?;
    assert!(sources.price_history(|| false).rows.is_empty());
    let data = sources.price_history(|| true);
    assert_eq!(data.rows["local/model-x"], [14, 3, 10, 0]);
    let editor = PriceEditor {
        history: Some(data),
        ..Default::default()
    };
    let (rows, _) = editor.discover(&Settings::default(), Filter::Missing);
    assert_eq!(rows.len(), 1);
    assert!(!rows[0].source.contains("synthetic-message"));
    Ok(())
}

#[test]
fn workspace_seeds_only_empty_uninitialized_tables_and_respects_deletions() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("workspace.json");
    let fresh = Settings::load(&path)?;
    assert_eq!(fresh.pricing.0.len(), 36);
    assert!(fresh.pricing.0.values().all(|r| r.builtin && r.valid()));
    assert_eq!(
        fresh.pricing.0["gpt-5-nano"].labels(),
        ["0.05", "0.4", "0.005", "0"]
    );
    std::fs::write(&path, br#"{"version":8,"pricing":{}}"#)?;
    let mut empty = Settings::load(&path)?;
    assert_eq!(empty.pricing.0, fresh.pricing.0);
    empty.pricing.0.clear();
    empty.save(&path)?;
    assert!(Settings::load(&path)?.pricing.0.is_empty());
    std::fs::write(
        &path,
        br#"{"version":8,"pricing":{"mine":{"usd_e8":[1,2,3,4],"source":"LiteLLM"}}}"#,
    )?;
    let mut old = Settings::load(&path)?;
    assert_eq!(old.pricing.0.len(), 1);
    assert!(old.pricing.0["mine"].source_id.is_empty());
    assert_eq!(old.pricing.0["mine"].synced_at_ms, None);
    old.pricing.0.get_mut("mine").unwrap().source_id = "invalid\nid".into();
    assert!(!old.pricing.valid());
    Ok(())
}
