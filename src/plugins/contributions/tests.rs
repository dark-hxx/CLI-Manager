use super::*;
use crate::model::Language::{Chinese, English};
use crate::plugins::{
    Action, Manifest, host::Host, registry::Store, services::Effect, trust::Change,
};
use serde_json::{Value, json};
use std::path::Path;

fn sample() -> Value {
    let action = json!({"type":"open-panel","panel":"main","presentation":"panel",
                        "reuse":"singleton","activation":"onDemand"});
    json!({
        "id":"example.toolbox","name":"Toolbox","type":"native","version":"1.0.0",
        "target":"windows-x64","apiVersion":1,"entry":"bin/plugin.exe","files":{},
        "requires":["commands.v2","ui.panel.v1","host.services.v1"],
        "meta":{"locales":{"zh-CN":{"command.info":"查看工具"}}},
        "contributes":{
            "commands":[{"id":"other","title":"Other","action":"native"},
                        {"id":"info","title":"Tool info","icon":"settings","action":action},
                        {"id":"second","title":"Second","action":action,"confirm":true}],
            "menus":[{"command":"second","location":"plugin-card","order":10},
                     {"command":"info","location":"plugin-card","order":-1},
                     {"command":"info","location":"palette"},
                     {"command":"second","location":"palette","defaultVisible":false},
                     {"command":"other","location":"plugin-menu"}]
        }
    })
}

fn validated(v: Value) -> Result<Manifest> {
    let m: Manifest = serde_json::from_value(v)?;
    m.contributes.validate(m.kind)?;
    m.validate_declarations()?;
    m.validate_presentation()?;
    Ok(m)
}

fn ready(v: Value) -> Result<Item> {
    Ok(Item {
        manifest: validated(v)?,
        origin: Default::default(),
        enabled: true,
        status: Status::Ready,
        previous: None,
        usage: None,
        values: Default::default(),
    })
}

#[test]
fn explicit_mounts_order_localize_and_ignore_unrelated_status_items() -> Result<()> {
    let mut item = ready(sample())?;
    let m = &item.manifest;
    assert_eq!(*m, serde_json::from_slice(&serde_json::to_vec(m)?)?);
    assert!(m.has_lazy_card());
    assert!(m.detail_commands().next().is_none());
    let cards = item.shortcuts_at(CARD, Chinese);
    assert_eq!(cards.len(), 2);
    assert_eq!(
        (&*cards[0].title, cards[0].glyph),
        ("查看工具", crate::style::GEAR)
    );
    assert_eq!(cards[1].command, "second");
    assert!(item.accepts(&cards[1]));
    let (cmd, lazy) = m.resolve(&cards[1])?;
    assert!(lazy && cmd.confirm);
    assert_eq!(cmd.singleton(), Some("main"));
    assert_eq!(item.shortcuts_at("palette", English)[0].title, "Tool info");
    assert_eq!(item.shortcuts_at("palette", English).len(), 1);
    assert!(item.shortcuts_at("statusBar", English).is_empty());
    assert!(item.shortcuts_at("plugin-menu", English).is_empty());
    let mut wrong = cards[1].clone();
    wrong.location = Some("palette");
    assert!(m.resolve(&wrong).is_err());
    assert!(!item.accepts(&item.shortcut(cmd, English)));
    let mut v = sample();
    v["requires"] = json!([
        "commands.v2",
        "host.services.v1",
        "ui.panel.v1",
        "ui.panel.live.v1",
        "ui.panel.dashboard.v1"
    ]);
    v["contributes"]["statusBar"] = json!({"text":"Different","command":"other"});
    v["contributes"]["menus"][0]["defaultVisible"] = json!(false);
    v["contributes"]["menus"][1]["defaultVisible"] = json!(false);
    item = ready(v)?;
    assert!(!item.manifest.has_lazy_card());
    assert!(item.shortcuts_at(CARD, Chinese).is_empty());
    assert!(!item.accepts(&cards[0]));
    item.status = Status::Running(4);
    assert_eq!(
        item.shortcuts_at("plugin-menu", English)[0].command,
        "other"
    );
    assert_eq!(
        item.shortcuts_at("statusBar", English)[0].title,
        "Different"
    );
    assert!(item.shortcuts_at(CARD, Chinese).is_empty());
    Ok(())
}

#[test]
fn manual_and_hidden_commands_cannot_activate_or_bypass_grants() -> Result<()> {
    let mut v = sample();
    v["contributes"]["commands"][1]["action"]["activation"] = json!("manual");
    v["contributes"]["commands"][1]["action"]["reuse"] = json!("new");
    v["contributes"]["menus"][0]["defaultVisible"] = json!(false);
    let mut item = ready(v)?;
    assert!(!item.manifest.has_lazy_card());
    assert!(item.shortcuts_at(CARD, Chinese).is_empty());
    item.status = Status::Running(5);
    let cmd = item.shortcuts_at(CARD, English).remove(0);
    let (command, lazy) = item.manifest.resolve(&cmd)?;
    assert!(!lazy && command.singleton().is_none());
    item.status = Status::Ready;
    assert!(!item.accepts(&cmd));
    let mut v = sample();
    v["permissions"] = json!(["agent.activity"]);
    v["requires"]
        .as_array_mut()
        .unwrap()
        .push(json!("agent.activity.v1"));
    let mut item = ready(v)?;
    assert!(item.needs_activity_grant());
    assert!(item.shortcuts_at("palette", English).is_empty());
    assert!(!item.accepts(&item.shortcuts_at(CARD, English)[0]));
    item.status = Status::Blocked("withdrawn".into());
    assert!(item.shortcuts_at(CARD, English).is_empty());
    Ok(())
}

#[test]
fn malformed_declarations_are_rejected_before_registration() {
    for (pointer, value) in [
        ("/requires/0", json!("commands.v1")),
        ("/requires/1", json!("ui.menu.v1")),
        ("/contributes/commands/1/action/activation", json!("auto")),
        ("/contributes/commands/1/action/type", json!("launch")),
        ("/contributes/commands/1/action/reuse", json!("multiple")),
        ("/contributes/commands/1/action/panel", json!("../path")),
        (
            "/contributes/commands/1/action/presentation",
            json!("webview"),
        ),
        ("/contributes/commands/1/icon", json!("url")),
        ("/contributes/menus/0/command", json!("missing")),
        ("/contributes/menus/0/command", json!("info")),
        ("/contributes/menus/0/order", Value::Null),
        ("/contributes/menus/3/defaultVisible", json!(0)),
        ("/contributes/menus/0/location", json!("other")),
    ] {
        let mut v = sample();
        *v.pointer_mut(pointer).unwrap() = value;
        assert!(validated(v).is_err(), "accepted {pointer}");
    }
    let mut v = sample();
    v["contributes"]["commands"][1]["action"]["args"] = json!([]);
    assert!(validated(v).is_err());
}

#[test]
#[ignore = "Set CLI_MANAGER_PANEL_FIXTURE to the SDK demo.panel --panel package"]
fn sdk_panel_roundtrip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(dir.path(), None))?;
    host.apply(Action::Trust(Change::Developer(true)), None, true)?;
    let preview = host.inspect(Path::new(&std::env::var("CLI_MANAGER_PANEL_FIXTURE")?))?;
    let id = preview.id.clone();
    assert_eq!(id, "demo.panel");
    host.apply(Action::Install, Some(preview), true)?;
    host.apply(Action::Enable(id.clone()), None, true)?;
    let item = host.items().remove(0);
    assert!(item.manifest.contributes.status_bar.is_none());
    let mut card = item.shortcuts_at(CARD, Chinese).remove(0);
    assert_eq!(card.title, "查看运行环境");
    assert!(host.execute(card.clone(), false).is_err());
    let mut stale = card.clone();
    stale.location = Some("terminal.context");
    assert!(host.execute(stale, true).is_err());
    assert!(
        host.execute(
            item.shortcut(&item.manifest.contributes.commands[0], English),
            true
        )
        .is_err()
    );
    if item.manifest.contributes.commands[0].confirm {
        assert!(host.execute(card.clone(), true).is_err());
        card.confirmed = true;
    }
    assert_eq!(host.items()[0].status, Status::Ready);
    assert!(matches!(
        host.execute(card.clone(), true)?,
        Effect::Panel(_)
    ));
    let running = host.items()[0].status.clone();
    assert!(matches!(running, Status::Running(_)));
    let mut palette = item.shortcuts_at("palette", English).remove(0);
    palette.confirmed = card.confirmed;
    assert!(matches!(host.execute(palette, true)?, Effect::Panel(_)));
    assert_eq!(host.items()[0].status, running);
    host.apply(Action::Disable(id), None, true)?;
    assert!(host.execute(card, true).is_err());
    Ok(())
}
