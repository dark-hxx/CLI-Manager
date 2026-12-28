use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const LITE: &str = r#"{
    "gpt-5.2":{"input_cost_per_token":0.000002,"output_cost_per_token":"1.02e-5",
        "cache_read_input_token_cost":2.5e-7,"cache_creation_input_token_cost":"0.0000025"},
    "vendor/opus":{"prompt_cost_per_token":"0.000003","completion_cost_per_token":0},
    "skip":{"description":"not pricing"}
}"#;
const ROUTER: &str = r#"{"data":[
    {"id":"openai/gpt-5.2","pricing":{"prompt":"3e-6","completion":"0.000005","input_cache_read":"1e-6","input_cache_write":"0.00000375"}},
    {"id":"unsupported","pricing":{"prompt":"-1","completion":"-1"}}
]}"#;

#[test]
fn online_matches_do_not_hide_a_feed_behind_regional_aliases_or_mix_free_variants() {
    let query = vec!["gpt-5.2".into(), "gpt-5.2:free".into()];
    let update=sync_prices(query, Default::default(), || true, |url,_,_| {
        if url==Feed::OpenRouter.url(){
            Ok(ROUTER.as_bytes().to_owned())
        }else{
            let mut data=json!({"gpt-5.2":{"input_cost_per_token":0.000001},"gpt-5.2:free":{"input_cost_per_token":0}});
            for i in 0..10 {
                data[format!("a{i}/gpt-5.2")]=json!({"input_cost_per_token":"1.2e-6"});
            }
            Ok(data.to_string().into_bytes())
        }
    }).unwrap();
    let choices = update.results["gpt-5.2"].as_ref().unwrap();
    assert_eq!(choices.items.len(), 5);
    assert_eq!(choices.chosen().0, "gpt-5.2");
    assert!(
        choices
            .items
            .iter()
            .any(|(_, v)| v.source == Some(Feed::OpenRouter))
    );
    assert!(choices.items.iter().all(|(_, v)| v.usd_e8[0] > 0));
    assert_eq!(
        update.results["gpt-5.2:free"].as_ref().unwrap().items.len(),
        1
    );
}

fn fixture(url: &str, limit: usize, current: &dyn Fn() -> bool) -> Result<Vec<u8>, String> {
    assert_eq!(limit, MAX_BYTES);
    assert!(current());
    let body = match url {
        "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json" => {
            LITE
        }
        "https://openrouter.ai/api/v1/models" => ROUTER,
        _ => panic!("unexpected URL"),
    };
    Ok(body.as_bytes().to_vec())
}

#[test]
fn price_feed_four_disjoint_buckets_and_number_boundaries() {
    let lite = Snapshot::parse(Feed::LiteLLM, LITE.as_bytes(), &|| true).unwrap();
    assert_eq!(lite.count, 2);
    assert_eq!(
        lite.by_key["gpt-5-2"][0].1.labels(),
        ["2", "10.2", "0.25", "2.5"]
    );
    let router = Snapshot::parse(Feed::OpenRouter, ROUTER.as_bytes(), &|| true).unwrap();
    assert_eq!(router.count, 1);
    assert_eq!(
        router.by_key["gpt-5-2"][0].1.labels(),
        ["3", "5", "1", "3.75"]
    );
    assert_eq!(
        Feed::OpenRouter
            .rates(&json!({"prompt":"0","cache_read":"0.000002","cache_creation":"1e-8"}))
            .unwrap()
            .labels(),
        ["0", "0", "2", "0.01"]
    );
    assert_eq!(token_cost("1e-14"), Some(1));
    assert_eq!(token_cost("1.5e-14"), Some(2));
    assert_eq!(token_cost("1.0000"), Some(MAX_RATE));
    assert_eq!(token_cost("0"), Some(0));
    for invalid in [
        "1.1", "-1", "NaN", "-0.0001", "1e-18", "1e9000", "0x01", "1.1.1", "1e-99999", "",
    ] {
        assert_eq!(token_cost(invalid), None, "{invalid}");
    }
}

#[test]
fn saved_rate_changes_only_after_review_and_source_round_trips() {
    let mut prefs = Settings::default();
    let mut editor = PriceEditor::default();
    let model = "gpt-5.2";
    let local = Rates::parse(["1"; 4]).unwrap();
    prefs.pricing.0.insert(model.into(), local.clone());
    let replacement =
        sync_prices(vec![model.into()], Default::default(), || true, fixture).unwrap();
    editor.accept_sync(replacement, Language::English, &prefs.pricing);
    assert_eq!(prefs.pricing.0[model], local);
    assert_eq!(editor.candidates[model].items.len(), 2);
    editor.candidates.get_mut(model).unwrap().selected = 1;
    editor.open(model.into(), Some(local.clone()));
    let Screen::Edit(d) = &editor.screen else {
        panic!()
    };
    assert_eq!(d.rates().unwrap().source, Some(Feed::OpenRouter));
    assert_eq!(d.suggested.as_deref(), Some("OpenRouter · openai/gpt-5.2"));
    editor.close_screen();
    assert_eq!(prefs.pricing.0[model], local);
    editor.preview_matches(&prefs);
    assert!(!editor.expired_review());
    prefs
        .pricing
        .apply(&editor.screen, Language::English)
        .unwrap();
    editor.after_apply(&prefs.pricing);
    assert!(editor.candidates.is_empty());
    let saved: Pricing =
        serde_json::from_str(&serde_json::to_string(&prefs.pricing).unwrap()).unwrap();
    assert_eq!(saved.0[model].source, Some(Feed::OpenRouter));
    assert_eq!(
        saved.model_cost(model, [1_000_000; 4]).as_deref(),
        Some("12.75")
    );
    editor.open(model.into(), Some(saved.0[model].clone()));
    let Screen::Edit(d) = &mut editor.screen else {
        panic!()
    };
    d.rates[0] = Line::from_text("7".into());
    assert!(d.rates().unwrap().source.is_none());
    assert!(
        serde_json::from_value::<Pricing>(json!({"x":{"usd_e8":[1,2,3,4],"source":"unknown"}}))
            .is_err()
    );
}

#[test]
fn cancel_and_target_limit_do_not_fetch_or_publish() {
    for (targets, active) in [
        (vec!["m".to_owned()], false),
        (Vec::new(), true),
        (vec!["model".into(); MAX_TARGETS + 1], true),
    ] {
        let response = sync_prices(
            targets,
            Default::default(),
            || active,
            |_, _, _| panic!("unexpected fetch"),
        );
        assert!(response.is_none());
    }
    let mut editor = PriceEditor::default();
    let owner = Arc::new(Scope::Visible);
    let ticket = Arc::downgrade(&owner);
    editor.online.pending = Some(owner);
    editor.blur();
    assert!(ticket.upgrade().is_none());
}

#[test]
fn partial_result_reuses_only_fresh_feeds_and_never_offers_expired_prices() {
    let targets = vec!["gpt-5.2".to_owned(), "new/opus-latest".into()];
    let first = sync_prices(
        targets.clone(),
        Default::default(),
        || true,
        |url, limit, current| {
            if url == Feed::OpenRouter.url() {
                Err("offline".into())
            } else {
                fixture(url, limit, current)
            }
        },
    )
    .unwrap();
    assert_eq!(first.status.matched, 2);
    assert_eq!(first.status.states[1], State::Failed);
    let count = AtomicUsize::new(0);
    let mut second = sync_prices(
        targets.clone(),
        first.cache,
        || true,
        |url, limit, current| {
            count.fetch_add(1, Ordering::SeqCst);
            fixture(url, limit, current)
        },
    )
    .unwrap();
    assert_eq!(count.load(Ordering::SeqCst), 1);
    assert_eq!(second.status.states[0], State::Cached);
    let old = Instant::now() - FRESH - Duration::from_secs(1);
    for snapshot in second.cache.iter_mut().flatten() {
        Arc::get_mut(snapshot).unwrap().fetched = old;
    }
    let invalid =
        sync_prices(targets, second.cache, || true, |_, _, _| Ok(b"{}".to_vec())).unwrap();
    assert_eq!(invalid.status.matched, 0);
    assert_eq!(invalid.status.states, [State::Invalid; 2]);
    let mut editor = PriceEditor::default();
    editor.accept_sync(invalid, Language::English, &Pricing::default());
    assert!(editor.error.is_some());
    assert!(editor.candidates.is_empty());
}

#[test]
fn batch_applies_only_displayed_rows_and_expiry_follows_the_selected_feed() {
    let mut prefs = Settings::default();
    let saved = "gpt-5.2";
    let missing = "opus-latest";
    prefs
        .pricing
        .0
        .insert(saved.into(), Rates::parse(["9"; 4]).unwrap());
    let mut editor = PriceEditor {
        history: Some(History {
            rows: BTreeMap::from([(missing.into(), [1; 4])]),
            partial: false,
        }),
        ..Default::default()
    };
    let update = sync_prices(
        vec![saved.into(), missing.into()],
        Default::default(),
        || true,
        fixture,
    )
    .unwrap();
    editor.accept_sync(update, Language::English, &prefs.pricing);
    let options = editor.candidates.get_mut(saved).unwrap();
    options.fetched.as_mut().unwrap()[Feed::LiteLLM as usize] = Some(Instant::now() - FRESH);
    assert!(options.expired());
    options.selected = 1;
    assert!(!options.expired());
    editor.filter = Filter::Saved;
    editor.preview_matches(&prefs);
    let Screen::Review(items) = &editor.screen else {
        panic!()
    };
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, saved);
    assert_eq!(items[0].1.source, Some(Feed::OpenRouter));
    prefs
        .pricing
        .apply(&editor.screen, Language::English)
        .unwrap();
    editor.after_apply(&prefs.pricing);
    assert!(editor.candidates.contains_key(missing));
    assert!(!prefs.pricing.0.contains_key(missing));
}

#[test]
fn incomplete_quotes_preserve_prices_but_explicit_zero_replaces_them() {
    let id = "opus";
    for batch in [false, true] {
        for explicit in [false, true] {
            let mut prefs = Settings::default();
            let mut editor = PriceEditor::default();
            let before = Rates::parse(["1", "2", "0.25", "3.75"]).unwrap();
            prefs.pricing.0.insert(id.into(), before.clone());
            let update = sync_prices(
                vec![id.into()],
                Default::default(),
                || true,
                |url, _, _| {
                    if url == Feed::OpenRouter.url() {
                        return Ok(ROUTER.as_bytes().to_vec());
                    }
                    let mut row =
                        json!({"input_cost_per_token":0.000002,"output_cost_per_token":"4e-6"});
                    if explicit {
                        row["cache_read_input_token_cost"] = json!(0);
                        row["cache_creation_input_token_cost"] = json!("0");
                    } else {
                        row["cache_read_input_token_cost"] = json!(null);
                    }
                    Ok(json!({"vendor/opus":row}).to_string().into_bytes())
                },
            )
            .unwrap();
            editor.accept_sync(update, Language::English, &prefs.pricing);
            let quoted = editor.candidates[id].chosen().1.clone();
            let expected = if explicit {
                ["2", "4", "0", "0"]
            } else {
                ["2", "4", "0.25", "3.75"]
            };
            assert_eq!(quoted.labels(), expected);
            assert_eq!(quoted.omitted, if explicit { 0 } else { 12 });
            editor.open_draft(id.into(), Some(before.clone()), false);
            let Screen::Edit(draft) = &editor.screen else {
                panic!()
            };
            assert!(draft.suggested.is_none());
            assert_eq!(draft.rates().unwrap(), before);
            editor.close_screen();
            assert_eq!(prefs.pricing.0[id], before);
            if batch {
                editor.preview_matches(&prefs);
                let Screen::Review(items) = &editor.screen else {
                    panic!()
                };
                assert_eq!(items[0].1, quoted);
            } else {
                editor.open(id.into(), Some(before));
                let Screen::Edit(draft) = &editor.screen else {
                    panic!()
                };
                assert_eq!(draft.rates().unwrap(), quoted);
            }
            prefs
                .pricing
                .apply(&editor.screen, Language::English)
                .unwrap();
            let saved: Pricing =
                serde_json::from_slice(&serde_json::to_vec(&prefs.pricing).unwrap()).unwrap();
            assert!(saved.valid());
            assert_eq!(saved.0[id], quoted);
            assert_eq!(saved.0[id].source_id, "vendor/opus");
            assert!(saved.0[id].synced_at_ms.is_some());
            assert_eq!(
                saved.model_cost(id, [0, 0, 1_000_000, 1_000_000]).unwrap(),
                if explicit { "0" } else { "4" }
            );
        }
    }
}

#[test]
fn missing_is_independent_of_search_and_only_unpriced_misses_are_reported() {
    let mut prefs = Settings::default();
    prefs
        .pricing
        .0
        .insert("manual".into(), Rates::parse(["1"; 4]).unwrap());
    let mut editor = PriceEditor::default();
    editor.finish_scan(
        &prefs,
        Some(History {
            rows: ["gpt-5.2", "opus", "missing", "manual"]
                .map(|s| (s.into(), [1; 4]))
                .into(),
            partial: false,
        }),
    );
    assert_eq!(editor.discovery, Some(4));
    assert!(editor.filter == Filter::Missing);
    editor.search = Line::from_text("gpt".into());
    assert_eq!(Scope::Visible.targets(&editor, &prefs), ["gpt-5.2"]);
    assert_eq!(
        Scope::Missing.targets(&editor, &prefs),
        ["gpt-5.2", "missing", "opus"]
    );
    let update = sync_prices(
        Scope::Missing.targets(&editor, &prefs),
        Default::default(),
        || true,
        fixture,
    )
    .unwrap();
    editor.online.pending = Some(Arc::new(Scope::Missing));
    editor.accept_sync(update, Language::English, &prefs.pricing);
    assert_eq!(editor.unmatched, ["missing"]);
    assert!(editor.search.query.is_empty() && editor.filter == Filter::Candidates);
    assert_eq!(Scope::Visible.targets(&editor, &prefs), ["gpt-5.2", "opus"]);
    let miss = sync_prices(vec!["manual".into()], Default::default(), || true, fixture).unwrap();
    editor.accept_sync(miss, Language::English, &prefs.pricing);
    assert!(editor.unmatched.is_empty());
    assert!(editor.error.is_some());
}

#[test]
fn matching_prefers_requested_edition_and_keeps_selected_feed_across_syncs() {
    let id = "claude-3-haiku-20240307";
    let response = || {
        sync_prices(
            vec![id.into()],
            Default::default(),
            || true,
            |url, _, _| {
                Ok(if url==Feed::LiteLLM.url(){
            json!({"vendor/claude-3-haiku":{"input_cost_per_token":1e-6},
                   "gateway/anthropic.claude-3-haiku-20240307-v1:0":{"input_cost_per_token":2e-6}})
        }else{
            json!({"data":[{"id":"other/claude-3-haiku-20240307","pricing":{"prompt":"3e-6"}}]})
        }.to_string().into_bytes())
            },
        )
        .unwrap()
    };
    let mut editor = PriceEditor::default();
    let mut prefs = Settings::default();
    editor.accept_sync(response(), Language::English, &prefs.pricing);
    let choices = editor.candidates.get_mut(id).unwrap();
    assert_eq!(choices.chosen().1.labels()[0], "2");
    choices.selected = 1;
    prefs
        .pricing
        .0
        .insert(id.into(), choices.chosen().1.clone());
    editor.accept_sync(response(), Language::English, &prefs.pricing);
    assert_eq!(
        editor.candidates[id].chosen().1.source,
        Some(Feed::OpenRouter)
    );
    editor.search = Line::from_text("other/".into());
    editor.candidates.clear();
    assert_eq!(editor.discover(&prefs, Filter::Saved).0.len(), 1);
}

#[test]
fn gateway_wrapped_names_offer_the_inner_model_but_not_siblings_or_other_versions() {
    let suggest = |target: &str| {
        let update = sync_prices(
            vec![target.into()],
            Default::default(),
            || true,
            |url, _, _| {
                Ok(if url == Feed::LiteLLM.url() {
                    json!({
                        "claude-opus-4":{"input_cost_per_token":1.5e-5},
                        "claude-sonnet-4":{"input_cost_per_token":3e-6},
                        "gemini/gemini-4-argon":{"input_cost_per_token":9e-6},
                        "gemini/gemini-4-neon":{"input_cost_per_token":2e-6},
                        "xai/grok-4.5":{"input_cost_per_token":4e-6},
                        "xai/grok-4.5-mini":{"input_cost_per_token":1e-6}
                    })
                } else {
                    json!({"data":[
                        {"id":"google/gemini-4-neon","pricing":{"prompt":"2e-6"}},
                        {"id":"google/gemini-4-neon:batch","pricing":{"prompt":"1e-6"}},
                        {"id":"google/gemini-4-neon:free","pricing":{"prompt":"0"}}
                    ]})
                }
                .to_string()
                .into_bytes())
            },
        )
        .unwrap();
        update.results[target].as_ref().map_or(Vec::new(), |c| {
            c.items.iter().map(|(id, _)| id.clone()).collect()
        })
    };
    assert_eq!(
        suggest("ccs-claude-anyrouter--gemini-4-neon-cc-format"),
        [
            "gemini/gemini-4-neon",
            "google/gemini-4-neon",
            "google/gemini-4-neon:batch"
        ]
    );
    assert_eq!(suggest("grok-4.5-build-free")[0], "xai/grok-4.5");
    assert_eq!(suggest("relay-grok-4.5-mini-x")[0], "xai/grok-4.5-mini");
    assert_eq!(suggest("grok4.5")[0], "xai/grok-4.5");
    assert_eq!(suggest("claude-4-sonnet")[0], "claude-sonnet-4");
    for unknown in ["gemini-4-xenon", "relay-claude-opus-4-9-x", "claude"] {
        assert!(suggest(unknown).is_empty(), "{unknown}");
    }
}
