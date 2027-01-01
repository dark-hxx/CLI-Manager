use super::{Action, Kind, Manifest, Status, host::Host, registry::Store};
use crate::model::Language::{Chinese, English};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use zip::{ZipWriter, write::SimpleFileOptions};

#[test]
fn has_enabled_remote_workspace_tracks_install_enable_disable_and_non_remote() -> Result<()> {
    let make_item =
        |id: &str, enabled: bool, status: Status, reqs: &[&str]| -> Result<super::Item> {
            let m: Manifest = serde_json::from_value(serde_json::json!({
                "id": id,
                "name": id,
                "version": "1.0.0",
                "apiVersion": 1,
                "type": "native",
                "target": "windows-x64",
                "entry": "bin/plugin.exe",
                "files": {},
                "requires": reqs,
                "permissions": []
            }))?;
            Ok(super::Item {
                manifest: m,
                origin: super::trust::Origin::Developer,
                enabled,
                status,
                values: Default::default(),
                previous: None,
                usage: None,
            })
        };

    let mut panel = super::Panel::default();
    assert!(!panel.has_enabled_remote_workspace());

    // Non-remote enabled plugin must not show the local section header.
    panel.items = vec![make_item(
        "example.other",
        true,
        Status::Ready,
        &[super::capabilities::CONTEXT],
    )?];
    assert!(!panel.has_enabled_remote_workspace());

    // Installed but disabled remote plugin must not show it either.
    panel.items = vec![make_item(
        "example.remote",
        false,
        Status::Disabled,
        &[
            super::capabilities::REMOTE_BRIDGE,
            super::capabilities::REMOTE_WORKSPACE,
        ],
    )?];
    assert!(!panel.has_enabled_remote_workspace());

    // Blocked remote plugin must not show it even if enabled flag is true.
    panel.items[0].enabled = true;
    panel.items[0].status = Status::Blocked("revoked".into());
    assert!(!panel.has_enabled_remote_workspace());

    // Enabled & ready/running remote plugin shows it.
    panel.items[0].status = Status::Ready;
    assert!(panel.has_enabled_remote_workspace());

    // Uninstalled (removed) hides it again.
    panel.items.clear();
    assert!(!panel.has_enabled_remote_workspace());
    Ok(())
}

#[test]
fn sidebar_menu_mount_appears_on_enable_and_vanishes_on_disable_or_uninstall() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut m: Manifest = serde_json::from_value(serde_json::json!({
        "id":"example.sidebar","name":"Sidebar Demo","version":"1.0.0","apiVersion":1,
        "type":"declarative","target":"universal","entry":"panel.json","files":{},
        "requires":["commands.v2"],
        "contributes":{
            "commands":[{"id":"open","title":"Open panel","icon":"server","action":{"notify":"ok"}}],
            "menus":[{"location":"sidebar","command":"open","order":10}]
        }
    }))?;
    m.contributes.validate(m.kind)?;
    m.validate_declarations()?;
    let payload = b"{}";
    m.files.insert(
        "panel.json".into(),
        format!("{:x}", Sha256::digest(payload)),
    );
    let pkg_path = root.path().join("sidebar.fdplug");
    {
        let mut zip = ZipWriter::new(fs::File::create(&pkg_path)?);
        let manifest_bytes = serde_json::to_vec(&m)?;
        zip.start_file("manifest.json", SimpleFileOptions::default())?;
        zip.write_all(&manifest_bytes)?;
        zip.start_file("panel.json", SimpleFileOptions::default())?;
        zip.write_all(payload)?;
        zip.finish()?;
    }
    let mut host = Host::load(Store::new(root.path(), None))?;
    let preview = host.inspect(&pkg_path)?;
    host.apply(Action::Install, Some(preview), true)?;
    let mut panel = super::Panel::default();
    panel.items = host.items();
    assert!(panel.commands_at("sidebar", English).is_empty());
    host.apply(Action::Enable("example.sidebar".into()), None, true)?;
    panel.items = host.items();
    let mounted = panel.commands_at("sidebar", English);
    assert_eq!(mounted.len(), 1);
    assert_eq!(mounted[0].title, "Open panel");
    host.apply(Action::Disable("example.sidebar".into()), None, true)?;
    panel.items = host.items();
    assert!(panel.commands_at("sidebar", English).is_empty());
    host.apply(Action::Enable("example.sidebar".into()), None, true)?;
    panel.items = host.items();
    assert_eq!(panel.commands_at("sidebar", English).len(), 1);
    host.apply(Action::Uninstall("example.sidebar".into()), None, true)?;
    panel.items = host.items();
    assert!(panel.commands_at("sidebar", English).is_empty());
    Ok(())
}

#[test]
fn dashboard_entry_uses_only_the_declared_native_primary_command() -> Result<()> {
    let mut m: Manifest = serde_json::from_value(serde_json::json!({
        "id":"example.console", "name":"Console", "version":"2.0.0", "apiVersion":1,
        "type":"native", "target":"windows-x64", "entry":"console.exe", "files":{},
        "requires":["host.services.v1","ui.panel.v1","ui.panel.live.v1","ui.panel.dashboard.v1"],
        "contributes":{
            "commands":[{"id":"other","title":"Other","action":"native"},
                        {"id":"display","title":"View","action":"native"}],
            "statusBar":{"text":"Console","command":"display"}
        }
    }))?;
    assert_eq!(m.legacy_panel().unwrap().id, "display");
    m.contributes.commands[1].confirm = true;
    assert!(m.legacy_panel().is_none());
    m.contributes.commands[1].confirm = false;
    m.contributes.commands[1].action = super::contributions::Operation::Terminal;
    assert!(m.legacy_panel().is_none());
    m.contributes.commands[1].action = super::contributions::Operation::Native;
    m.requires.clear();
    assert!(m.legacy_panel().is_none());
    Ok(())
}

/// 装过对话模式插件的登记还要能读，否则其他插件也一起打不开；但不能再装。
#[test]
fn the_former_conversation_plugin_is_readable_but_refused() -> Result<()> {
    let m: Manifest = serde_json::from_value(serde_json::json!({
        "id":"demo.chat","name":"Chat","type":"declarative","version":"1.0.0",
        "target":"universal","apiVersion":1,"entry":"chat.json","files":{},
        "requires":["terminal.conversation.v1"],
        "contributes":{"commands":[{"id":"toggle","title":"Switch","action":{"view":"conversation"}}]}
    }))?;
    m.contributes.validate(m.kind)?;
    m.validate_declarations()?;
    assert!(m.compatible().unwrap_err().to_string().contains("已经内置"));
    Ok(())
}

#[test]
fn terminal_declarations_are_native_required_and_confirmed() -> Result<()> {
    let mut m: Manifest = serde_json::from_value(serde_json::json!({
        "id":"demo.terminal","name":"Console","type":"native","version":"1.0.0",
        "target":"windows-x64","apiVersion":1,"entry":"bin/plugin.exe","files":{},
        "permissions":[],"contributes":{"commands":[{"id":"open","title":"Console","action":"terminal"}]}
    }))?;
    assert!(m.contributes.validate(m.kind).is_err());
    m.contributes.commands[0].confirm = true;
    m.contributes.validate(m.kind)?;
    assert!(m.contributes.validate(Kind::Declarative).is_err());
    assert!(m.validate_declarations().is_err());
    m.optional.push(super::capabilities::TERMINAL.into());
    assert!(m.validate_declarations().is_err());
    m.requires = std::mem::take(&mut m.optional);
    m.validate_declarations()?;
    m.compatible()?;
    m.requires.push(super::capabilities::BINDING.into());
    m.validate_declarations()?;
    m.requires.push(super::capabilities::PANEL.into());
    assert!(m.validate_declarations().is_err());
    m.requires.push(super::services::CAPABILITY.into());
    m.validate_declarations()?;
    m.compatible()?;
    m.contributes.commands.clear();
    assert!(m.validate_declarations().is_err());
    m.requires.retain(|k| k != super::capabilities::TERMINAL);
    m.validate_declarations()?;
    m.requires.retain(|k| k != super::capabilities::PANEL);
    assert!(m.validate_declarations().is_err());
    Ok(())
}

#[test]
fn remote_capabilities_enforce_native_required_and_dependency_chain() -> Result<()> {
    use super::capabilities::{
        CONTEXT, REMOTE_BRIDGE, REMOTE_TELEMETRY, REMOTE_WORKSPACE, TERMINAL_V2,
    };
    let make = |kind: &str, entry: &str, req: &[&str], opt: &[&str]| -> Result<Manifest> {
        Ok(serde_json::from_value(serde_json::json!({
            "id":"demo.remote","name":"Remote","type":kind,"version":"1.0.0",
            "target": if kind == "native" { "windows-x64" } else { "universal" },
            "apiVersion":1,"entry":entry,"files":{},
            "requires":req,"optional":opt,"permissions":[]
        }))?)
    };

    // Valid full stack (may also coexist with terminal.provider.v1 if declared with terminal cmd).
    let full = make(
        "native",
        "bin/plugin.exe",
        &[
            CONTEXT,
            super::services::CAPABILITY,
            REMOTE_BRIDGE,
            REMOTE_WORKSPACE,
            TERMINAL_V2,
            REMOTE_TELEMETRY,
        ],
        &[],
    )?;
    full.validate_declarations()?;
    full.compatible()?;

    // Valid minimal bridge-only native plugin.
    let minimal = make("native", "bin/plugin.exe", &[CONTEXT, REMOTE_BRIDGE], &[])?;
    minimal.validate_declarations()?;
    minimal.compatible()?;

    // Missing dependencies rejected.
    for bad_req in [
        vec![REMOTE_BRIDGE],
        vec![CONTEXT, REMOTE_BRIDGE, REMOTE_WORKSPACE],
        vec![CONTEXT, super::services::CAPABILITY, REMOTE_WORKSPACE],
        vec![TERMINAL_V2],
        vec![CONTEXT, REMOTE_BRIDGE, REMOTE_TELEMETRY],
        vec![
            CONTEXT,
            super::services::CAPABILITY,
            REMOTE_BRIDGE,
            REMOTE_WORKSPACE,
            REMOTE_TELEMETRY,
        ],
        vec![CONTEXT, REMOTE_BRIDGE, TERMINAL_V2, REMOTE_TELEMETRY],
    ] {
        let m = make("native", "bin/plugin.exe", &bad_req, &[])?;
        assert!(
            m.validate_declarations().is_err(),
            "expected failure for requires={bad_req:?}"
        );
    }

    // Optional placement rejected for all four remote capabilities.
    for opt in [
        REMOTE_BRIDGE,
        REMOTE_WORKSPACE,
        TERMINAL_V2,
        REMOTE_TELEMETRY,
    ] {
        let m = make(
            "native",
            "bin/plugin.exe",
            &[CONTEXT, super::services::CAPABILITY],
            &[opt],
        )?;
        assert!(
            m.validate_declarations().is_err(),
            "expected optional failure for {opt}"
        );
    }

    // Non-native plugins rejected.
    for kind in ["resource", "declarative"] {
        let m = make(kind, "data.json", &[CONTEXT, REMOTE_BRIDGE], &[])?;
        assert!(
            m.validate_declarations().is_err(),
            "expected non-native failure for {kind}"
        );
    }
    Ok(())
}

#[test]
#[ignore = "Set CLI_MANAGER_TERMINAL_FIXTURE to an SDK-generated demo.terminal --terminal package"]
fn sdk_terminal_fixture_roundtrip() -> Result<()> {
    use super::services::Effect;
    use crate::terminal::{Session, Size};
    use std::time::{Duration, Instant};
    fn wait(predicate: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !predicate() {
            assert!(Instant::now() < deadline, "terminal response timeout");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), None))?;
    let id = "demo.terminal";
    let path = std::env::var_os("CLI_MANAGER_TERMINAL_FIXTURE").expect("select SDK fixture");
    host.apply(
        Action::Trust(super::trust::Change::Developer(true)),
        None,
        true,
    )?;
    let preview = host.inspect(Path::new(&path))?;
    assert_eq!(preview.id, id);
    host.apply(Action::Install, Some(preview), true)?;
    host.apply(Action::Enable(id.into()), None, true)?;
    host.apply(Action::Start(id.into()), None, true)?;
    let item = host.items().remove(0);
    let mut cmd = item.shortcut(&item.manifest.contributes.commands[0], English);
    assert!(host.execute(cmd.clone(), true).is_err());
    cmd.confirmed = true;
    assert!(host.execute(cmd.clone(), false).is_err());
    let open = |host: &mut Host| -> Result<Session> {
        let Effect::Terminal(stream) = host.execute(cmd.clone(), true)? else {
            anyhow::bail!("terminal expected");
        };
        Ok(Session::attach_plugin(stream, 500)?.0)
    };
    let mut first = open(&mut host)?;
    let second = open(&mut host)?;
    assert!(first.is_plugin() && first.writable() && first.cwd.as_os_str().is_empty());
    wait(|| first.text().contains("console>") && second.text().contains("console>"));
    first.resize(Size {
        cols: 112,
        rows: 37,
        ..Size::INITIAL
    });
    assert!(first.input("echo 你好\rsize\r".as_bytes().to_vec()));
    wait(|| first.text().contains("112x37"));
    assert!(first.text().matches("你好").count() >= 2);
    assert!(!second.text().contains("你好"));
    assert!(second.input(b"size\r".to_vec()));
    wait(|| second.text().contains("96x28"));
    host.probe(id)?;
    first.terminate_plugin();
    wait(|| first.done());
    assert_eq!(first.code(), Some(0));
    assert!(!first.input(b"x".to_vec()) && second.writable());
    host.apply(
        Action::Trust(super::trust::Change::Developer(false)),
        None,
        true,
    )?;
    wait(|| second.done());
    assert!(!second.input(b"x".to_vec()));
    assert!(host.execute(cmd, true).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "Set CLI_MANAGER_TAP_FIXTURE to a locally built Tap Code control-panel package"]
fn tap_dashboard_package_roundtrip() -> Result<()> {
    use super::{host::Invocation, services::Effect};
    let root = tempfile::tempdir()?;
    // Use the same compiled trust root as the desktop when testing market upgrades.
    let trusted = Some(super::official_key()?);
    let mut host = Host::load(Store::new(root.path(), trusted))?;
    host.present(super::presentation::Presentation {
        lang: English,
        theme: crate::style::Theme::new(false),
        font: "Test".into(),
        size: 14,
    });
    host.apply(
        Action::Trust(super::trust::Change::Developer(true)),
        None,
        true,
    )?;
    let id = "fardock.tap-code";
    let older = std::env::var("CLI_MANAGER_TAP_OLD_FIXTURE").ok();
    if let Some(path) = &older {
        let old = host.inspect(Path::new(path))?;
        assert_eq!(old.id, id);
        host.apply(Action::Install, Some(old), true)?;
        host.apply(Action::Enable(id.into()), None, true)?;
        host.apply(Action::Start(id.into()), None, true)?;
        fs::write(host.store.storage(id)?.join("fixture-data"), "retained")?;
    }
    let preview = host.inspect(Path::new(&std::env::var("CLI_MANAGER_TAP_FIXTURE")?))?;
    assert_eq!(preview.id, id);
    host.apply(Action::Install, Some(preview), true)?;
    if older.is_none() {
        host.apply(Action::Enable(id.into()), None, true)?;
        assert_eq!(host.items()[0].status, Status::Ready);
    } else {
        assert_eq!(
            fs::read_to_string(host.store.storage(id)?.join("fixture-data"))?,
            "retained"
        );
        host.probe(id)?;
    }
    let item = host.items().remove(0);
    assert_eq!(item.manifest.contributes.commands.len(), 1);
    assert!(!item.manifest.requests(super::capabilities::TERMINAL));
    assert!(item.manifest.requests(super::capabilities::BINDING));
    let cmd = item
        .manifest
        .contributes
        .commands
        .iter()
        .find(|c| c.id == "manage")
        .unwrap();
    let open = || Invocation::Command(item.shortcuts_at(super::CARD, English).remove(0));
    if older.is_none() {
        // Ordinary commands and stale UI events must not implicitly start code.
        assert!(host.execute(item.shortcut(cmd, English), true).is_err());
        assert!(
            host.dispatch(open(), false, Some(1), Default::default())
                .is_err()
        );
        let mut stale = item.shortcuts_at(super::CARD, English).remove(0);
        stale.version.push_str("-stale");
        assert!(host.execute(stale, true).is_err());
        let mut wrong = item.shortcuts_at(super::CARD, English).remove(0);
        wrong.command = "not-the-panel".into();
        assert!(host.execute(wrong, true).is_err());
        assert_eq!(host.items()[0].status, Status::Ready);
    }
    let panel = |action: &str| Invocation::Panel {
        plugin: id.into(),
        version: item.manifest.version.clone(),
        action: action.into(),
        text: None,
    };
    let Effect::Panel(spec) = host.dispatch(open(), true, Some(1), Default::default())? else {
        anyhow::bail!("dashboard expected");
    };
    let running = host.items()[0].status.clone();
    assert!(matches!(running, Status::Running(_)));
    assert!(matches!(
        host.dispatch(open(), true, Some(1), Default::default())?,
        Effect::Panel(_)
    ));
    assert_eq!(
        host.items()[0].status,
        running,
        "must reuse the live process"
    );
    assert!(item.manifest.requests(super::capabilities::INLINE));
    assert!(item.manifest.requests(super::capabilities::PATH_PICKER));
    assert!(item.manifest.requests(super::capabilities::PACKAGE));
    assert!(item.manifest.requests(super::capabilities::MANAGED));
    #[cfg(windows)]
    if std::env::var_os("CLI_MANAGER_TAP_CHECK_ENTRY").is_some() {
        // The package must reject this ticket before resolving any installation.
        let exe = host.store.checked(&item.manifest, item.origin)?;
        let result = super::runtime::component::run(
            &exe,
            &host.store.storage(id)?,
            "component.start",
            serde_json::json!({"service":"componentV2","request":{"invalid":true}}),
        );
        assert_eq!(result.unwrap_err().to_string(), "Invalid component ticket");
    }
    assert!(item.manifest.requests(super::capabilities::SELECTION));
    assert_eq!(spec.live.unwrap().dashboard.unwrap().sections.len(), 2);
    if let Ok(path) = std::env::var("CLI_MANAGER_TAP_PREVIEW_ZIP") {
        if spec.actions.iter().any(|a| a.id == "source.local") {
            host.dispatch(panel("source.local"), true, Some(1), Default::default())?;
        }
        let choice = Invocation::Panel {
            plugin: id.into(),
            version: item.manifest.version.clone(),
            action: "source.zip".into(),
            text: Some(path),
        };
        let Effect::Panel(preview) = host.dispatch(choice, true, Some(1), Default::default())?
        else {
            anyhow::bail!("Expected archive preview")
        };
        assert!(
            preview
                .actions
                .iter()
                .any(|a| a.id == "source.save" && a.confirm)
        );
        assert!(
            !preview
                .actions
                .iter()
                .any(|a| a.id == "component.update" || a.id == "component.install")
        );
        assert!(
            preview
                .live
                .unwrap()
                .dashboard
                .unwrap()
                .sections
                .iter()
                .any(|s| s.body.contains("SHA-256"))
        );
        host.dispatch(panel("source.cancel"), true, Some(1), Default::default())?;
    }
    assert!(
        spec.actions
            .iter()
            .any(|a| a.id == "component.check" && a.confirm && !a.paste)
    );
    assert!(
        host.dispatch(panel("manual"), true, Some(2), Default::default())
            .is_err()
    );
    if std::env::var_os("CLI_MANAGER_TAP_CHECK_RELEASE").is_some() {
        host.dispatch(open(), true, Some(1), Default::default())?;
        let Effect::Panel(result) =
            host.dispatch(panel("component.check"), true, Some(1), Default::default())?
        else {
            anyhow::bail!("Expected package callback");
        };
        let board = result.live.unwrap().dashboard.unwrap();
        assert!(
            board.sections.iter().any(|s| s.body.contains("GitHub ")),
            "plugin should display the remote version"
        );
    }
    host.dispatch(open(), true, Some(1), Default::default())?;
    let Effect::Panel(manual) =
        host.dispatch(panel("manual"), true, Some(1), Default::default())?
    else {
        anyhow::bail!("manual connection expected");
    };
    assert!(manual.live.is_some_and(|l| l.dashboard.is_some()));
    assert!(
        manual
            .actions
            .iter()
            .any(|a| a.id == "base" && a.confirm && a.paste)
    );
    assert!(!host.store.storage(id)?.join("connection.dpapi").exists());
    host.apply(Action::Stop(id.into()), None, true)?;
    assert!(
        host.dispatch(panel("manual"), true, Some(1), Default::default())
            .is_err()
    );
    assert_eq!(host.items()[0].status, Status::Ready);
    assert!(matches!(
        host.dispatch(open(), true, Some(1), Default::default())?,
        Effect::Panel(_)
    ));
    host.apply(Action::Disable(id.into()), None, true)?;
    assert!(
        host.dispatch(open(), true, Some(1), Default::default())
            .is_err()
    );
    assert_eq!(host.items()[0].status, Status::Disabled);
    Ok(())
}

impl Host {
    fn invoke(&mut self, shortcut: super::Shortcut, writable: bool) -> Result<String> {
        match self.execute(shortcut, writable)? {
            super::services::Effect::Message(s) => Ok(s),
            _ => anyhow::bail!("expected legacy text response"),
        }
    }
}

fn package(root: &Path, version: &str) -> Result<PathBuf> {
    let data = br#"{"title":"Example"}"#;
    let m = Manifest {
        id: "example.cards".into(),
        name: "示例".into(),
        description: String::new(),
        kind: Kind::Declarative,
        version: version.into(),
        target: "universal".into(),
        api_version: 1,
        entry: "panel.json".into(),
        meta: serde_json::from_value(serde_json::json!({
            "icon":"branch","locales":{"en-US":{"name":"Cards","command.toggle":"Toggle",
              "setting.active":"Focus mode","status.text":"Focus","status.offText":"Rest"}}
        }))?,
        contributes: serde_json::from_value(serde_json::json!({
            "commands":[{"id":"toggle","title":"切换模式","action":{"toggle":"active"}},
            {"id":"review","title":"确认","action":{"notify":"Accepted"},"confirm":true}],
            "settings":[{"key":"active","title":"专注模式","default":false}],
            "menus":[{"location":"terminal.context","command":"toggle"},{"location":"file.context","command":"toggle"}],
            "statusBar":{"text":"专注","offText":"休息","setting":"active","command":"toggle"}
        }))?,
        permissions: vec![],
        requires: vec![],
        optional: vec![],
        files: [(
            "panel.json".to_owned(),
            format!("{:x}", Sha256::digest(data)),
        )]
        .into(),
    };
    let path = root.join(format!("示例 {version}.fdplug"));
    let mut zip = ZipWriter::new(fs::File::create(&path)?);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("manifest.json", options)?;
    zip.write_all(&serde_json::to_vec(&m)?)?;
    zip.start_file("panel.json", options)?;
    zip.write_all(data)?;
    zip.finish()?;
    Ok(path)
}

#[test]
fn registration_is_scoped_persistent_and_revocable() -> Result<()> {
    let root = tempfile::tempdir()?;
    let open = || Host::load(Store::new(root.path(), None));
    let mut host = open()?;
    let id = "example.cards";
    let preview = host.inspect(&package(root.path(), "1.0.0")?)?;
    host.apply(Action::Install, Some(preview), true)?;
    let mut panel = super::Panel::default();
    panel.items = host.items();
    assert!(panel.commands_at("palette", Chinese).is_empty());
    host.apply(Action::Enable(id.into()), None, true)?;
    panel.items = host.items();
    let action = panel.commands_at("palette", Chinese).remove(0);
    assert_eq!(
        panel.commands_at("file.context", Chinese),
        std::slice::from_ref(&action)
    );
    assert_eq!(
        panel.commands_at("terminal.context", Chinese),
        std::slice::from_ref(&action)
    );
    let status = panel.commands_at("statusBar", Chinese).remove(0);
    assert_eq!(status.title, "休息");
    assert_eq!(status.status_tooltip(Chinese, true), "示例\n点击切换模式");
    assert_eq!(status.status_tooltip(Chinese, false), "示例\n暂不可用");
    let mut review = panel.commands_at("palette", English).remove(1);
    assert!(host.invoke(review.clone(), true).is_err());
    review.confirmed = true;
    assert!(host.invoke(review, true)?.ends_with("Accepted"));
    let before = panel.items[0].manifest.clone();
    for location in ["palette", "file.context", "terminal.context"] {
        let shortcut = panel.commands_at(location, English).remove(0);
        assert_eq!(shortcut.title, "Toggle");
        assert_eq!(shortcut.name, "Cards");
        assert_eq!(shortcut.glyph, crate::style::BRANCH);
    }
    let status = panel.commands_at("statusBar", English).remove(0);
    assert_eq!(status.title, "Rest");
    assert_eq!(status.status_tooltip(English, true), "Cards\nClick: Toggle");
    assert_eq!(panel.items[0].manifest, before);
    assert!(host.invoke(action.clone(), false).is_err());
    assert!(host.invoke(action.clone(), true)?.ends_with("开"));
    let mut host = open()?;
    panel.items = host.items();
    let status = panel.commands_at("statusBar", Chinese).remove(0);
    assert_eq!(status.title, "专注");
    assert_eq!(status.status_tooltip(Chinese, true), "示例\n点击切换模式");
    assert!(
        host.apply(
            Action::Configure(id.into(), "other".into(), true),
            None,
            true
        )
        .is_err()
    );
    let mut c = panel.items[0].manifest.contributes.clone();
    c.commands.clear();
    assert!(c.validate(Kind::Declarative).is_err());
    host.apply(Action::Disable(id.into()), None, true)?;
    assert!(host.invoke(action, true).is_err());
    panel.items = host.items();
    assert!(panel.commands_at("statusBar", Chinese).is_empty());
    assert!(panel.commands_at("terminal.context", Chinese).is_empty());
    Ok(())
}

#[test]
fn install_enable_reopen_disable_uninstall_preserves_private_storage() -> Result<()> {
    let root = tempfile::tempdir()?;
    let open = || Host::load(Store::new(root.path(), None));
    let mut host = open()?;
    let path = package(root.path(), "1.0.0")?;
    let preview = host.inspect(&path)?;
    assert!(host.items().is_empty());
    host.apply(Action::Install, Some(preview), true)?;
    assert_eq!(host.items()[0].status, Status::Disabled);
    let id = "example.cards";
    host.apply(Action::Enable(id.into()), None, true)?;
    drop(host);
    let mut host = open()?;
    assert_eq!(host.items()[0].status, Status::Ready);
    assert!(host.apply(Action::Start(id.into()), None, true).is_err());
    let storage = Store::new(root.path(), None).storage(id)?.join("private");
    fs::write(&storage, b"keep")?;
    host.apply(Action::Disable(id.into()), None, true)?;
    assert!(!open()?.items()[0].enabled);
    host.apply(Action::Uninstall(id.into()), None, true)?;
    assert_eq!(fs::read(storage)?, b"keep");
    assert!(!root.path().join("plugins/installed/example.cards").exists());
    assert!(open()?.items().is_empty());
    Ok(())
}

#[test]
fn staged_packages_cannot_change_after_preview_and_read_only_cannot_mutate() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), None))?;
    let path = package(root.path(), "1.0.0")?;
    let candidate = host.inspect(&path)?;
    let staging = root.path().join("plugins/staging");
    let staged = fs::read_dir(&staging)?.next().unwrap()?.path();
    fs::write(staged.join("panel.json"), b"{}")?;
    assert!(host.apply(Action::Install, Some(candidate), true).is_err());
    assert!(!staged.exists());
    let candidate = host.inspect(&path)?;
    assert!(host.apply(Action::Install, Some(candidate), false).is_err());
    assert!(host.items().is_empty());
    assert!(fs::read_dir(&staging)?.next().is_none());
    assert!(!root.path().join("plugins/registry.json").exists());
    Ok(())
}

#[test]
fn upgrade_is_immutable_retains_one_prior_version_and_rolls_back_on_conflict() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), None))?;
    let id = "example.cards";
    let dir = root.path().join("plugins/installed").join(id);
    for version in ["1.0.0", "1.0.1", "1.1.0"] {
        let path = package(root.path(), version)?;
        let candidate = host.inspect(&path)?;
        host.apply(Action::Install, Some(candidate), true)?;
        assert_eq!(host.items()[0].enabled, version != "1.0.0");
        assert!(host.inspect(&path).is_err());
        host.apply(Action::Enable(id.into()), None, true)?;
    }
    assert_eq!(fs::read_dir(&dir)?.count(), 2);
    assert!(!dir.join("1.0.0").exists());
    assert!(host.inspect(&package(root.path(), "1.0.2")?).is_err());
    let candidate = host.inspect(&package(root.path(), "2.0.0")?)?;
    let file = root.path().join("plugins/registry.json");
    let original = fs::read(&file)?;
    fs::write(&file, b"{")?;
    assert!(host.apply(Action::Install, Some(candidate), true).is_err());
    assert_eq!(fs::read(&file)?, b"{");
    assert!(!dir.join("2.0.0").exists());
    assert_eq!(host.items()[0].manifest.version, "1.1.0");
    fs::write(&file, original)?;
    fs::write(dir.join("1.1.0/user.txt"), b"foreign")?;
    assert!(
        host.apply(Action::Uninstall(id.into()), None, true)
            .is_err()
    );
    assert_eq!(fs::read(dir.join("1.1.0/user.txt"))?, b"foreign");
    assert!(host.items().is_empty());
    Ok(())
}

#[test]
fn rollback_rechecks_retained_files_preserves_settings_and_requires_enable() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), None))?;
    let id = "example.cards";
    for ver in ["1.0.0", "2.0.0"] {
        let preview = host.inspect(&package(root.path(), ver)?)?;
        host.apply(Action::Install, Some(preview), true)?;
        host.apply(Action::Enable(id.into()), None, true)?;
        if ver == "1.0.0" {
            host.apply(
                Action::Configure(id.into(), "active".into(), true),
                None,
                true,
            )?;
        }
    }
    let file = root
        .path()
        .join("plugins/installed/example.cards/1.0.0/panel.json");
    let old = fs::read(&file)?;
    fs::write(&file, b"{}")?;
    let rollback = Action::Rollback(id.into());
    assert!(host.apply(rollback.clone(), None, true).is_err());
    assert_eq!(host.items()[0].manifest.version, "2.0.0");
    fs::write(&file, old)?;
    assert!(host.apply(rollback.clone(), None, false).is_err());
    host.apply(rollback.clone(), None, true)?;
    let item = host.items().remove(0);
    assert_eq!(item.manifest.version, "1.0.0");
    assert!(item.values["active"] == true && !item.enabled && item.previous.is_none());
    assert!(host.apply(rollback, None, true).is_err());
    Ok(())
}

#[test]
fn registry_rejects_linked_storage_and_registry_files() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::new(dir.path(), None);
    let root = dir.path().join("plugins");
    fs::create_dir(&root)?;
    let outside = dir.path().join("external");
    fs::write(&outside, b"{}")?;
    fs::hard_link(&outside, root.join("registry.json"))?;
    assert!(store.load().is_err());
    assert!(store.storage("../foreign").is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path(), root.join("storage"))?;
        assert!(store.storage("example.cards").is_err());
        assert!(!dir.path().join("example.cards").exists());
    }
    Ok(())
}

#[test]
fn signed_package_to_real_child_and_back_across_restarts() -> Result<()> {
    use anyhow::Context;
    use base64::{Engine, engine::general_purpose::STANDARD};
    use ed25519_dalek::{Signer, SigningKey};
    use std::process::Command;
    let root = tempfile::tempdir()?;
    let dir = root.path();
    let entry = format!("bin/hello{}", std::env::consts::EXE_SUFFIX);
    fs::create_dir(dir.join("bin"))?;
    let mut compiler = Command::new("rustc");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        compiler.creation_flags(0x0800_0000);
    }
    assert!(
        compiler
            .arg("--edition=2024")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/plugins/runtime/fixture.rs"))
            .arg("-o")
            .arg(dir.join(&entry))
            .status()?
            .success()
    );
    let bytes = fs::read(dir.join(&entry))?;
    let id = "example.hello";
    let target = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-x64",
        _ => anyhow::bail!("unsupported host"),
    };
    let manifest = Manifest {
        id: id.into(),
        name: "Hello".into(),
        description: String::new(),
        version: "1.2.3".into(),
        kind: Kind::Native,
        target: target.into(),
        api_version: 1,
        entry: entry.clone(),
        meta: Default::default(),
        contributes: serde_json::from_value(serde_json::json!({
            "commands":[{"id":"greet","title":"Hello","action":"native"}],
            "settings":[{"key":"compact","title":"Compact","default":false}]
        }))?,
        permissions: vec![],
        requires: vec![],
        optional: vec![],
        files: [(entry.clone(), format!("{:x}", Sha256::digest(&bytes)))].into(),
    };
    let key = SigningKey::from_bytes(&[27; 32]);
    let raw = serde_json::to_vec(&manifest)?;
    let signature = serde_json::to_vec(
        &serde_json::json!({"signature":STANDARD.encode(key.sign(&raw).to_bytes())}),
    )?;
    let path = dir.join("Hello world.fdplug");
    let mut zip = ZipWriter::new(fs::File::create(&path)?);
    for (name, data) in [
        ("manifest.json", &raw),
        ("signature.json", &signature),
        (entry.as_str(), &bytes),
    ] {
        zip.start_file(
            name,
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )?;
        zip.write_all(data)?;
    }
    drop(zip.finish()?);
    let open = || Host::load(Store::new(dir, Some(key.verifying_key().to_bytes())));
    let mut host = open()?;
    let preview = host.inspect(&path)?;
    host.apply(Action::Install, Some(preview), true)?;
    assert!(host.apply(Action::Start(id.into()), None, true).is_err());
    host.apply(Action::Enable(id.into()), None, true)?;
    drop(host);
    let mut host = open()?;
    assert_eq!(host.items()[0].status, Status::Ready);
    // Swap the payload before its first launch. Truncating a recently executed image
    // can collide with a Windows image section, even after its process has exited.
    let binary = dir
        .join("plugins/installed/example.hello/1.2.3")
        .join(&entry);
    let intact = dir.join("intact");
    fs::rename(&binary, &intact).context("set aside signed executable")?;
    fs::write(&binary, b"changed").context("stage invalid executable")?;
    let failure = host
        .apply(Action::Start(id.into()), None, true)
        .unwrap_err();
    assert!(format!("{failure:#}").contains("SHA-256"), "{failure:#}");
    assert!(matches!(host.items()[0].status, Status::Failed(_)));
    fs::rename(&binary, dir.join("changed")).context("remove invalid executable")?;
    fs::rename(&intact, &binary).context("restore original signed image")?;
    let mode = host.store.storage(id)?.join("mode");
    fs::write(&mode, "bad-pong")?;
    assert!(host.apply(Action::Start(id.into()), None, true).is_err());
    assert_eq!(host.items()[0].status, Status::Unresponsive);
    fs::write(&mode, "hang-after-start")?;
    host.apply(Action::Restart(id.into()), None, true)?;
    assert!(!host.check_health(), "no probe immediately after startup");
    assert!(host.probe(id).is_err());
    assert_eq!(host.items()[0].status, Status::Unresponsive);
    fs::write(&mode, "hello")?;
    host.apply(Action::Restart(id.into()), None, true)
        .context("retry verified plugin")?;
    assert!(matches!(host.items()[0].status, Status::Running(_)));
    assert!(host.apply(Action::Start(id.into()), None, true).is_err());
    host.probe(id)?;
    assert!(matches!(host.items()[0].status, Status::Running(pid) if pid != 0));
    host.apply(Action::Restart(id.into()), None, true)?;
    host.sample(true);
    host.sample(false);
    assert!(host.items()[0].usage.is_none());
    let item = host.items().remove(0);
    let shortcut = item.shortcut(&item.manifest.contributes.commands[0], Default::default());
    assert!(
        host.invoke(shortcut.clone(), true)?
            .contains("native plugin process")
    );
    host.apply(
        Action::Configure(id.into(), "compact".into(), true),
        None,
        true,
    )?;
    assert_eq!(host.invoke(shortcut, true)?, "[Hello] Hello!");
    // Signed update of a real running native child; the next image fails activation.
    let build = |version: &str, require_context: bool| -> Result<PathBuf> {
        let mut upgraded = manifest.clone();
        upgraded.version = version.into();
        if require_context {
            upgraded.requires.push(super::capabilities::CONTEXT.into());
        }
        let raw = serde_json::to_vec(&upgraded)?;
        let sig = serde_json::to_vec(
            &serde_json::json!({"signature":STANDARD.encode(key.sign(&raw).to_bytes())}),
        )?;
        let target = dir.join(format!("hello-{version}.fdplug"));
        let mut zip = ZipWriter::new(fs::File::create(&target)?);
        for (name, data) in [
            ("manifest.json", raw.as_slice()),
            ("signature.json", sig.as_slice()),
            (entry.as_str(), bytes.as_slice()),
        ] {
            zip.start_file(name, SimpleFileOptions::default())?;
            zip.write_all(data)?;
        }
        zip.finish()?;
        Ok(target)
    };
    let good = build("1.2.4", false)?;
    let original = host.items()[0].status.clone();
    let invalid = host.inspect(&good)?;
    let staged = fs::read_dir(dir.join("plugins/staging"))?
        .next()
        .unwrap()?
        .path();
    fs::write(staged.join(&entry), b"corrupt")?;
    assert!(host.apply(Action::Install, Some(invalid), true).is_err());
    assert_eq!(host.items()[0].status, original);
    host.probe(id)?;
    let upgrade = host.inspect(&good)?;
    host.apply(Action::Install, Some(upgrade), true)?;
    host.probe(id)?;
    let active = host.items().remove(0);
    assert_eq!(active.manifest.version, "1.2.4");
    assert!(active.enabled && active.values["compact"] == true);
    // This valid signed package promises hostContext, but the fixture cannot answer it.
    let bad = build("1.2.5", true)?;
    let upgrade = host.inspect(&bad)?;
    let reason = host
        .apply(Action::Install, Some(upgrade), true)
        .unwrap_err();
    assert!(
        format!("{reason:#}").contains("Previous plugin restored"),
        "{reason:#}"
    );
    host.probe(id)?;
    let restored = host.items().remove(0);
    assert_eq!(restored.manifest, active.manifest);
    assert_eq!(restored.previous, active.previous);
    assert_eq!(restored.values, active.values);
    assert_eq!(open()?.items()[0].manifest, active.manifest);
    assert!(!dir.join("plugins/installed/example.hello/1.2.5").exists());
    host.apply(Action::Stop(id.into()), None, true)?;
    let pending = host.inspect(&build("1.2.6", false)?)?;
    host.apply(Action::Install, Some(pending), true)?;
    assert!(host.items()[0].enabled);
    assert_eq!(host.items()[0].status, Status::Ready);
    host.apply(Action::Start(id.into()), None, true)?;
    host.apply(Action::Disable(id.into()), None, true)?;
    assert_eq!(host.items()[0].status, Status::Disabled);
    host.apply(Action::Enable(id.into()), None, true)?;
    host.apply(Action::Start(id.into()), None, true)
        .context("restart after disable")?;
    host.apply(Action::Uninstall(id.into()), None, true)
        .context("uninstall running plugin")?;
    assert!(!binary.exists());
    assert!(open()?.items().is_empty());
    // The ordinary build has no market key. Revocation must also stop a live child.
    use super::trust::{Change, parse_key};
    let public = key.verifying_key().to_bytes();
    assert_eq!(parse_key(&STANDARD.encode(public))?, public);
    assert!(parse_key("not a public key").is_err());
    assert!(parse_key(&STANDARD.encode([0; 32])).is_err());
    let add = Action::Trust(Change::Add(public));
    assert!(host.apply(add.clone(), None, true).is_err());
    let local = || Host::load(Store::new(dir, None));
    let mut h = local()?;
    h.apply(add.clone(), None, true)?;
    assert!(h.apply(add.clone(), None, true).is_err());
    let mut h = local()?;
    let staged = h.inspect(&path)?;
    h.apply(Action::Install, Some(staged), true)?;
    h.apply(Action::Enable(id.into()), None, true)?;
    h.apply(Action::Start(id.into()), None, true)?;
    let item = h.items().remove(0);
    let cmd = item.shortcut(&item.manifest.contributes.commands[0], Default::default());
    h.apply(Action::Trust(Change::Remove(public)), None, true)?;
    assert!(matches!(h.items()[0].status, Status::Blocked(_)));
    assert!(h.invoke(cmd, true).is_err());
    assert!(h.probe(id).is_err());
    assert!(h.apply(Action::Start(id.into()), None, true).is_err());
    let mut h = local()?;
    h.apply(add, None, true)?;
    assert_eq!(h.items()[0].status, Status::Disabled);
    h.apply(Action::Uninstall(id.into()), None, true)?;
    Ok(())
}

#[test]
fn activity_requires_an_explicit_native_setting_no_toggle_or_default_grant() -> Result<()> {
    let mut c: super::Contributions = serde_json::from_value(serde_json::json!({
        "settings":[{"key":"host.agentActivity","default":false,"title":"Follow activity"}]
    }))?;
    assert!(c.validate(Kind::Declarative).is_err());
    c.validate(Kind::Native)?;
    c.settings[0].default = true.into();
    assert!(c.validate(Kind::Native).is_err());
    c.settings[0].default = false.into();
    c.commands.push(serde_json::from_value(serde_json::json!({
        "id":"toggle","title":"Toggle","action":{"toggle":"host.agentActivity"}
    }))?);
    assert!(c.validate(Kind::Native).is_err());
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "Requires an explicitly built local Mikan 0.2.0 package and a left secondary display"]
fn codex_pet_plugin_end_to_end() -> Result<()> {
    use super::{AGENT_ACTIVITY, trust::Change};
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint},
    };
    let point = POINT { x: -420, y: 420 };
    // SAFETY: read-only test of the window position before launching the fixture.
    assert!(!unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONULL) }.is_invalid());
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), None))?;
    let id = "cli-manager.mikan";
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target/mikan-local/cli-manager.mikan-0.2.0-windows-x64.fdplug");
    host.apply(Action::Trust(Change::Developer(true)), None, true)?;
    let staged = host.inspect(&package)?;
    assert_eq!(staged.id, id);
    host.apply(Action::Install, Some(staged), true)?;
    let folder = host.store.storage(id)?;
    fs::write(folder.join("mikan-position.txt"), "-420 420 2")?;
    fs::create_dir(folder.join("pets"))?;
    let mut zip = ZipWriter::new(fs::File::create(folder.join("pets/qa.zip"))?);
    zip.start_file("pet.json", SimpleFileOptions::default())?;
    zip.write_all(br#"{"id":"qa","displayName":"Test","spritesheetPath":"sheet.webp"}"#)?;
    zip.start_file("sheet.webp", SimpleFileOptions::default())?;
    let mut pixels = image::RgbaImage::new(1536, 1872);
    for (x, y, pixel) in pixels.enumerate_pixels_mut() {
        if (48..144).contains(&(x % 192)) && (56..152).contains(&(y % 208)) {
            let row = y / 208;
            *pixel = image::Rgba([(row * 25) as u8, 100, 210, 255]);
        }
    }
    image::codecs::webp::WebPEncoder::new_lossless(&mut zip).encode(
        pixels.as_raw(),
        1536,
        1872,
        image::ExtendedColorType::Rgba8,
    )?;
    zip.finish()?;
    fs::write(folder.join("current-pet.txt"), "local:qa")?;
    host.apply(Action::Enable(id.into()), None, true)?;
    host.apply(Action::Start(id.into()), None, true)?;
    assert!(!host.send_activity("working", &Default::default()));
    host.apply(
        Action::Configure(id.into(), AGENT_ACTIVITY.into(), true),
        None,
        true,
    )?;
    for state in ["working", "waiting", "success", "error", "idle"] {
        assert!(!host.send_activity(state, &Default::default()));
        std::thread::sleep(std::time::Duration::from_millis(400));
        host.probe(id)?;
    }
    let item = host.items().remove(0);
    for command in ["pet", "feed", "nap", "toggle", "toggle", "size"] {
        let shortcut = item.shortcut(
            item.manifest
                .contributes
                .commands
                .iter()
                .find(|c| c.id == command)
                .unwrap(),
            Default::default(),
        );
        let reply = host.invoke(shortcut, true)?;
        assert!(!reply.contains("Unknown command") && !reply.contains("Window unavailable"));
    }
    host.apply(Action::Restart(id.into()), None, true)?;
    assert!(!host.send_activity("working", &Default::default()));
    host.apply(
        Action::Configure(id.into(), AGENT_ACTIVITY.into(), false),
        None,
        true,
    )?;
    assert!(!host.send_activity("waiting", &Default::default()));
    host.probe(id)?;
    host.apply(Action::Disable(id.into()), None, true)?;
    host.apply(Action::Uninstall(id.into()), None, true)?;
    assert!(folder.join("pets/qa.zip").is_file());
    Ok(())
}

#[test]
#[ignore = "Set CLI_MANAGER_CONTEXT_FIXTURE to an SDK-generated example.context --host package"]
fn sdk_context_fixture_roundtrip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut host = Host::load(Store::new(root.path(), None))?;
    let id = "example.context";
    let mut ui = super::presentation::Presentation {
        lang: English,
        theme: crate::style::Theme::new(false),
        font: "Test".into(),
        size: 14,
    };
    host.present(ui.clone());
    let path = std::env::var_os("CLI_MANAGER_CONTEXT_FIXTURE")
        .expect("choose the locally built test fixture");
    host.apply(
        Action::Trust(super::trust::Change::Developer(true)),
        None,
        true,
    )?;
    let preview = host.inspect(Path::new(&path))?;
    assert_eq!(preview.id, id);
    host.apply(Action::Install, Some(preview), true)?;
    host.apply(Action::Enable(id.into()), None, true)?;
    host.apply(Action::Start(id.into()), None, true)?;
    let item = host.items().remove(0);
    let cmd = item.shortcut(&item.manifest.contributes.commands[0], Default::default());
    for (key, expected) in [
        ("actions", "menu"),
        ("preferences", "settings"),
        ("data", "storage"),
        ("copy", "copy"),
    ] {
        let mut shortcut = cmd.clone();
        shortcut.command = key.into();
        let effect = host.execute(shortcut, true)?;
        use super::services::Effect;
        match (expected, effect) {
            ("menu", Effect::Menu) | ("settings", Effect::Settings) => {}
            ("storage", Effect::Storage(p)) => assert_eq!(p, host.store.storage(id)?),
            ("copy", Effect::Copy(s)) => assert!(s.contains(env!("CARGO_PKG_VERSION"))),
            _ => anyhow::bail!("unexpected service response"),
        }
    }
    let grant = |v| Action::Configure(id.into(), super::AGENT_ACTIVITY.into(), v);
    assert!(!host.send_activity("working", &Default::default()));
    let initial = host.invoke(cmd.clone(), true)?;
    assert!(
        initial.contains(env!("CARGO_PKG_VERSION")) && initial.contains("not shared"),
        "{initial}"
    );
    assert!(host.apply(grant(true), None, false).is_err());
    host.apply(grant(true), None, true)?;
    let mut panel = super::Panel::default();
    panel.events.sync(&host.items());
    panel.record_agent_event(crate::settings::Event::Running);
    panel.record_agent_event(crate::settings::Event::Waiting);
    for _ in 0..2 {
        assert!(!host.send_activity("waiting", &panel.events));
    }
    let report = host.invoke(cmd.clone(), true)?;
    assert!(
        report.contains("Waiting") && report.contains("2 events"),
        "{report}"
    );
    host.apply(grant(false), None, true)?;
    assert!(host.invoke(cmd.clone(), true)?.contains("not shared"));
    let field = |k: &str, v| Action::SetField(id.into(), k.into(), v);
    assert!(host.apply(field("scale", 103.into()), None, true).is_err());
    host.apply(field("scale", 120.into()), None, true)?;
    host.apply(field("detail", "brief".into()), None, true)?;
    let detail = host.invoke(cmd.clone(), true)?;
    assert!(
        detail.contains("120%") && !detail.contains(super::package::target()),
        "{detail}"
    );
    host.apply(Action::ResetFields(id.into()), None, true)?;
    assert!(host.invoke(cmd.clone(), true)?.contains("100%"));
    ui.lang = Chinese;
    ui.theme = crate::style::Theme::new(true);
    ui.theme.accent = 0x1a9be1;
    assert!(!host.present(ui.clone()));
    assert!(!host.present(ui));
    let localized = host.invoke(cmd.clone(), true)?;
    assert!(
        localized.contains("[宿主信息]") && localized.contains("浅色 · #1a9be1 · 未共享"),
        "{localized}"
    );
    host.apply(
        Action::Configure(id.into(), "compact".into(), true),
        None,
        true,
    )?;
    assert_eq!(host.invoke(cmd, true)?, "[宿主信息] 浅色 · 未共享");
    assert_eq!(host.items()[0].status, item.status);
    host.apply(Action::Uninstall(id.into()), None, true)?;

    // Exercise the same unsigned SDK binary with mandatory, not optional, sharing.
    let mut manifest = item.manifest;
    manifest
        .optional
        .retain(|s| s != super::capabilities::ACTIVITY);
    manifest.requires.push(super::capabilities::ACTIVITY.into());
    let required = root.path().join("required.fdplug");
    let mut source = zip::ZipArchive::new(fs::File::open(&path)?)?;
    let mut zip = ZipWriter::new(fs::File::create(&required)?);
    zip.start_file("manifest.json", SimpleFileOptions::default())?;
    zip.write_all(&serde_json::to_vec(&manifest)?)?;
    zip.raw_copy_file(source.by_name(&manifest.entry)?)?;
    drop(zip.finish()?);
    let preview = host.inspect(&required)?;
    host.apply(Action::Install, Some(preview), true)?;
    host.apply(Action::Enable(id.into()), None, true)?;
    assert!(host.apply(Action::Start(id.into()), None, true).is_err());
    host.apply(grant(true), None, true)?;
    host.apply(Action::Start(id.into()), None, true)?;
    assert!(matches!(host.items()[0].status, Status::Running(_)));
    host.apply(grant(false), None, true)?;
    assert_eq!(host.items()[0].status, Status::Ready);
    host.apply(Action::Uninstall(id.into()), None, true)?;
    Ok(())
}

#[test]
#[ignore = "Set CLIM_E2E_REMOTE_FDPLUG and CLIM_E2E_REMOTE_AGENT_EXE to run cross-process remote plugin E2E"]
fn e2e_remote_plugin_package_bridge_pair_terminal_and_revoke() -> Result<()> {
    use super::remote_bridge::{BULK_WINDOW, FLAG_END_STREAM, StreamItem};
    use super::remote_terminal::{
        RemoteConnState, RemoteControlRole, TerminalOpenMode, TerminalOpenReq,
    };
    use super::services::Effect;
    use std::net::TcpListener;
    use std::process::Command;
    use std::time::{Duration, Instant};

    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let fdplug = std::env::var_os("CLIM_E2E_REMOTE_FDPLUG")
        .expect("set CLIM_E2E_REMOTE_FDPLUG to packed .fdplug");
    let agent_exe = std::env::var_os("CLIM_E2E_REMOTE_AGENT_EXE")
        .expect("set CLIM_E2E_REMOTE_AGENT_EXE to agent binary");

    let host_dir = tempfile::tempdir()?;
    let agent_dir = tempfile::tempdir()?;
    let proj_dir = tempfile::tempdir()?;
    let codex_dir = tempfile::tempdir()?;
    fs::write(proj_dir.path().join("hello.txt"), "remote fixture")?;

    // Allocate an ephemeral loopback port and launch the headless Agent process.
    let probe = TcpListener::bind("127.0.0.1:0")?;
    let bind_addr = probe.local_addr()?.to_string();
    drop(probe);

    let mut agent_cmd = Command::new(&agent_exe);
    agent_cmd
        .args([
            "--agent",
            "serve",
            "--bind",
            &bind_addr,
            "--data-dir",
            agent_dir.path().to_str().unwrap(),
        ])
        .env("CODEX_HOME", codex_dir.path())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // The desktop host starts plugins with only System32 on PATH; git is added for `git.*`.
        let system = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32");
        let git = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .find(|dir| dir.join("git.exe").is_file())
            .expect("git is required");
        agent_cmd.env("PATH", std::env::join_paths([system, git])?);
        agent_cmd.creation_flags(0x0800_0000);
    }
    let _agent = ChildGuard(agent_cmd.spawn()?);

    let run_agent_cli = |args: &[&str]| -> Result<String> {
        let mut cmd = Command::new(&agent_exe);
        cmd.arg("--agent")
            .args(args)
            .args(["--data-dir", agent_dir.path().to_str().unwrap()]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd.output()?;
        anyhow::ensure!(
            out.status.success(),
            "agent cli {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };

    // Wait for Agent admin IPC readiness.
    let ready_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if run_agent_cli(&["sessions", "list"]).is_ok() {
            break;
        }
        assert!(Instant::now() < ready_deadline, "agent IPC did not start");
        std::thread::sleep(Duration::from_millis(100));
    }

    // Authorize project and generate one-time pairing URI.
    let add_out = run_agent_cli(&[
        "projects",
        "add",
        proj_dir.path().to_str().unwrap(),
        "--name",
        "e2e-proj",
    ])?;
    let proj_json: serde_json::Value = serde_json::from_str(&add_out)?;
    let remote_project_id = proj_json["id"].as_str().unwrap().to_owned();
    let pair_out = run_agent_cli(&["pair"])?;
    let pair_code = pair_out
        .lines()
        .find_map(|l| l.strip_prefix("Code:").map(|s| s.trim().to_owned()))
        .expect("pair output missing Code line");

    // 1. Install, enable, and start the real .fdplug inside Host.
    let mut host = Host::load(Store::new(host_dir.path(), None))?;
    host.present(super::presentation::Presentation {
        lang: English,
        theme: crate::style::Theme::new(false),
        font: "Test".into(),
        size: 14,
    });
    host.apply(
        Action::Trust(super::trust::Change::Developer(true)),
        None,
        true,
    )?;
    let preview = host.inspect(Path::new(&fdplug))?;
    let plugin_id = preview.id.clone();
    let version = preview.version.clone();
    host.apply(Action::Install, Some(preview), true)?;
    host.apply(Action::Enable(plugin_id.clone()), None, true)?;
    // 与主程序内嵌的包相同时，启用已经把它启动了。
    if !host.items().remove(0).active() {
        host.apply(Action::Start(plugin_id.clone()), None, true)?;
    }

    let item = host.items().remove(0);
    let cmd = item.shortcuts_at(super::CARD, Default::default()).remove(0);

    // 2. Open dashboard LivePanel and verify host PanelSpec::valid() accepts it
    //    with auto-started local listener and dual-card copy boxes (no CLI needed).
    let effect = host.dispatch(
        super::host::Invocation::Command(cmd),
        true,
        None,
        Default::default(),
    )?;
    let initial_panel = match effect {
        Effect::Panel(spec) => spec,
        _ => panic!("expected LivePanel"),
    };
    let left_rows = &initial_panel
        .live
        .as_ref()
        .unwrap()
        .dashboard
        .as_ref()
        .unwrap()
        .sections[0]
        .details
        .as_ref()
        .unwrap()
        .rows;
    assert!(left_rows[0].copy, "local IP:Port row should be copyable");
    assert!(left_rows[1].copy, "password row should be copyable");
    assert!(
        left_rows[1]
            .copy_value
            .as_deref()
            .is_some_and(|v| !v.is_empty()),
        "password row should provide copy_value"
    );

    // 2b. Verify hot port rebind + fixed password mode + temp refresh via panelAction.
    let rebind_probe = TcpListener::bind("127.0.0.1:0")?;
    let rebind_port = rebind_probe.local_addr()?.port();
    drop(rebind_probe);
    let rebound = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "host.port".into(),
            text: Some(rebind_port.to_string()),
        },
        true,
        None,
        Default::default(),
    )?;
    if let Effect::Panel(spec) = rebound {
        let row0 = &spec
            .live
            .as_ref()
            .unwrap()
            .dashboard
            .as_ref()
            .unwrap()
            .sections[0]
            .details
            .as_ref()
            .unwrap()
            .rows[0];
        let ep = row0.copy_value.as_deref().unwrap_or(&row0.value);
        assert!(
            ep.ends_with(&format!(":{rebind_port}")),
            "hot rebind did not update displayed endpoint: {ep}"
        );
    } else {
        panic!("expected LivePanel after host.port");
    }
    let toggled = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "host.toggle_pw".into(),
            text: None,
        },
        true,
        None,
        Default::default(),
    )?;
    if let Effect::Panel(spec) = toggled {
        let row1 = &spec
            .live
            .as_ref()
            .unwrap()
            .dashboard
            .as_ref()
            .unwrap()
            .sections[0]
            .details
            .as_ref()
            .unwrap()
            .rows[1];
        assert!(
            row1.copy && row1.copy_value.as_deref().is_some_and(|v| !v.is_empty()),
            "hidden password row should remain copyable via copy_value"
        );
    } else {
        panic!("expected LivePanel after host.toggle_pw");
    }
    let _ = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "host.pw_mode".into(),
            text: Some("fixed".into()),
        },
        true,
        None,
        Default::default(),
    )?;
    let _ = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "host.fixed_pw".into(),
            text: Some("E2EFixedPass#9".into()),
        },
        true,
        None,
        Default::default(),
    )?;
    let _ = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "host.refresh_pw".into(),
            text: None,
        },
        true,
        None,
        Default::default(),
    )?;

    // 3. Connect to the separate ephemeral-port Agent using only IP:Port + password
    //    (zero 64-hex pairing URI), exercising the remote-desktop UX end-to-end.
    let _ = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "remote.addr".into(),
            text: Some(bind_addr.clone()),
        },
        true,
        None,
        Default::default(),
    )?;
    let _ = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "remote.password".into(),
            text: Some(pair_code),
        },
        true,
        None,
        Default::default(),
    )?;
    let _ = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "client.connect".into(),
            text: None,
        },
        true,
        None,
        Default::default(),
    )?;

    let bridge = host
        .plugin_bridge(&plugin_id)
        .cloned()
        .expect("remote bridge must be active");

    // 4. Poll workspace.list_hosts until paired host comes online & lists e2e-proj.
    let host_id = {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let v = bridge.call(
                "workspace.list_hosts",
                serde_json::json!({}),
                Duration::from_secs(5),
            )?;
            if let Some(h) = v["hosts"]
                .as_array()
                .and_then(|arr| arr.iter().find(|h| h["state"] == "online"))
            {
                break h["hostId"].as_str().unwrap().to_owned();
            }
            assert!(
                Instant::now() < deadline,
                "paired host did not come online: {v}"
            );
            std::thread::sleep(Duration::from_millis(100));
        }
    };

    let proj_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let v = bridge.call(
            "workspace.list_projects",
            serde_json::json!({ "hostId": host_id }),
            Duration::from_secs(5),
        )?;
        if v["projects"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|p| p["name"] == "e2e-proj"))
        {
            break;
        }
        assert!(
            Instant::now() < proj_deadline,
            "remote project list missing e2e-proj: {v}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // 4b. Projects shared while connected reach the cached list without a reconnect.
    let late_dir = tempfile::tempdir()?;
    run_agent_cli(&[
        "projects",
        "add",
        late_dir.path().to_str().unwrap(),
        "--name",
        "e2e-late",
    ])?;
    let push_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let v = bridge.call(
            "workspace.list_projects",
            serde_json::json!({ "hostId": host_id }),
            Duration::from_secs(5),
        )?;
        let names: Vec<_> = v["projects"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| p["name"].as_str())
            .collect();
        if names == ["e2e-proj", "e2e-late"] {
            break;
        }
        assert!(
            Instant::now() < push_deadline,
            "project shared while online did not reach the peer: {v}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // 4c. The outgoing record passes host validation and names the real computer,
    //     even though the plugin starts without the usual environment variables.
    let Effect::Panel(spec) = host.dispatch(
        super::host::Invocation::Panel {
            plugin: plugin_id.clone(),
            version: version.clone(),
            action: "poll".into(),
            text: None,
        },
        true,
        None,
        Default::default(),
    )?
    else {
        panic!("expected LivePanel after connecting");
    };
    let board = spec.live.unwrap().dashboard.unwrap();
    assert!(board.aligned);
    let record = &board.sections[3].details.as_ref().unwrap().rows[0];
    assert_eq!(record.status, Some(super::services::RowStatus::Online));
    assert!(record.value.starts_with(&bind_addr), "{}", record.value);
    let devices = run_agent_cli(&["devices", "list"])?;
    assert!(record.label != "clim-host", "host name fell back");
    assert!(!devices.contains("clim-desktop"), "{devices}");

    // 4d. The sidebar renames the host; an empty name brings the computer name back.
    let computer = record.label.clone();
    for (name, expected) in [("Build box", "Build box"), ("", computer.as_str())] {
        bridge.call(
            "workspace.rename_host",
            serde_json::json!({ "hostId": host_id, "name": name }),
            Duration::from_secs(5),
        )?;
        let v = bridge.call(
            "workspace.list_hosts",
            serde_json::json!({}),
            Duration::from_secs(5),
        )?;
        let host = v["hosts"]
            .as_array()
            .and_then(|arr| arr.iter().find(|h| h["hostId"] == host_id.as_str()))
            .expect("renamed host stays listed");
        assert_eq!(host["label"], expected);
        assert_eq!(host["state"], "online");
    }

    // 4e. The host asks which projects are shared before sending any of them.
    let shared = bridge.call(
        "workspace.shared_projects",
        serde_json::json!({}),
        Duration::from_secs(5),
    )?;
    assert_eq!(shared["projectIds"], serde_json::json!([]));

    // 5. Open remote terminal, verify shell output, attach 2nd reader, and test takeover.
    let shell = if cfg!(windows) { "cmd.exe" } else { "sh" };
    // 5a. A view-only open may not start a program on the controlled side.
    let denied = host.open_remote_terminal(
        &plugin_id,
        TerminalOpenReq {
            host_id: host_id.clone(),
            remote_project_id: remote_project_id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: shell.into(),
                resume_native_id: None,
            },
            cols: 100,
            rows: 30,
            read_only: true,
        },
    );
    let denied = denied.err().expect("view-only spawn must be refused");
    assert!(denied.to_string().contains("view-only"), "{denied:#}");

    // PowerShell lives outside System32 itself, so it must be found by full path.
    #[cfg(windows)]
    {
        let (stream, opened) = host.open_remote_terminal(
            &plugin_id,
            TerminalOpenReq {
                host_id: host_id.clone(),
                remote_project_id: remote_project_id.clone(),
                mode: TerminalOpenMode::Spawn {
                    tool: "powershell".into(),
                    resume_native_id: None,
                },
                cols: 100,
                rows: 30,
                read_only: false,
            },
        )?;
        let (shell, _rx) = crate::terminal::Session::attach_remote_plugin(stream, 1001)?;
        assert!(shell.input(b"echo ('PS_E2E_' + (40 + 2))\r\n".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let text: String = shell.screen().0.iter().map(String::as_str).collect();
            if text.contains("PS_E2E_42") {
                break;
            }
            assert!(Instant::now() < deadline, "PowerShell did not run: {text}");
            std::thread::sleep(Duration::from_millis(100));
        }

        // Without any hook installed, live stats follow the log this terminal keeps open.
        let id = "018f0012-aaaa-4000-8181-0123456789ab";
        let day = codex_dir.path().join("sessions/2027/01/01");
        fs::create_dir_all(&day)?;
        let log = day.join(format!("rollout-2027-01-01T00-00-00-{id}.jsonl"));
        let meta = serde_json::json!({"type": "session_meta", "payload": {
            "id": id, "cwd": proj_dir.path()}});
        fs::write(&log, format!("{meta}\n"))?;
        let hold = format!(
            "$log = [IO.File]::Open('{}', 'Append', 'Write', 'ReadWrite')\r\n",
            log.display()
        );
        assert!(shell.input(hold.into_bytes()));
        let (logs, accepted) = bridge.open_stream(
            "telemetry.subscribe_log",
            serde_json::json!({
                "hostId": host_id,
                "sessionId": opened.session_id,
                "tool": "codex",
            }),
            BULK_WINDOW,
            Duration::from_secs(10),
        )?;
        assert_eq!(accepted["accepted"], true);
        let mut buffer = crate::remote::RemoteLogBuffer::new(crate::model::Tool::Codex);
        let deadline = Instant::now() + Duration::from_secs(25);
        while buffer.stamp() == (0, 0) {
            assert!(Instant::now() < deadline, "no log without hooks");
            if let Ok(StreamItem::Data { payload, .. }) = logs.recv_timeout(Duration::from_secs(1))
            {
                assert!(buffer.apply_frame(&payload));
            }
        }
        let (_, parent, bytes) = buffer.snapshot_bytes();
        assert_eq!(parent, id);
        assert_eq!(bytes, format!("{meta}\n").into_bytes());
        logs.close(None);
        shell.input(b"$log.Close(); exit\r\n".to_vec());

        // Today's usage of the shared project is counted on the controlled side.
        let now = jiff::Zoned::now();
        let id = "018f0012-bbbb-4000-8181-0123456789ab";
        let rows = [
            serde_json::json!({"type": "session_meta", "payload": {
                "id": id, "cwd": proj_dir.path()}}),
            serde_json::json!({"type": "turn_context", "payload": {"model": "gpt-e2e"}}),
            serde_json::json!({"type": "event_msg", "timestamp": now.timestamp().to_string(),
                "payload": {"type": "token_count", "info": {"total_token_usage": {
                    "input_tokens": 30, "cached_input_tokens": 10, "output_tokens": 5}}}}),
        ];
        let text: String = rows.iter().map(|row| format!("{row}\n")).collect();
        fs::write(
            day.join(format!("rollout-2027-01-01T00-00-01-{id}.jsonl")),
            text,
        )?;
        let place = crate::remote::place::Place {
            plugin_id: plugin_id.clone(),
            host_id: host_id.clone(),
            project_id: remote_project_id.clone(),
            rel: String::new(),
        };
        // The desktop panel normally registers the bridge.
        crate::remote::link::register(&plugin_id, bridge.clone());
        let usage = place.call(
            "usage.today",
            serde_json::json!({
                "startMs": now.start_of_day()?.timestamp().as_millisecond(),
                "endMs": now.tomorrow()?.start_of_day()?.timestamp().as_millisecond(),
            }),
            &[],
            Duration::from_secs(20),
        )?;
        assert_eq!(
            usage.result["rows"],
            serde_json::json!({"gpt-e2e": [20, 5, 10, 0]})
        );

        // 文件、Git、系统状态和项目编辑经真实进程走一遍。
        let call = |method: &str, params: serde_json::Value, body: &[u8]| -> Result<_> {
            let reply = place.call(method, params, body, Duration::from_secs(20))?;
            anyhow::ensure!(
                reply.result.get("fault").is_none(),
                "{method}: {}",
                reply.result
            );
            Ok(reply)
        };
        let read = call("files.read", serde_json::json!({"path": "hello.txt"}), &[])?;
        assert_eq!(read.body, b"remote fixture");
        let save = serde_json::json!({
            "path": "hello.txt", "revision": read.result["revision"]});
        call("files.write", save.clone(), b"edited remotely")?;
        assert_eq!(
            fs::read(proj_dir.path().join("hello.txt"))?,
            b"edited remotely"
        );
        // 旧修订号不能覆盖新内容，项目外的路径不可读。
        assert!(call("files.write", save, b"stale").is_err());
        let outside = serde_json::json!({"path": "../secret"});
        assert!(call("files.read", outside, &[]).is_err());
        let made = serde_json::json!({"path": "", "name": "new.txt", "folder": false});
        call("files.create", made, &[])?;
        let renamed = serde_json::json!({"path": "new.txt", "name": "note.txt"});
        call("files.rename", renamed, &[])?;
        let listed = call("files.list", serde_json::json!({"path": ""}), &[])?;
        assert!(listed.result.to_string().contains("note.txt"));

        let git = Command::new("git")
            .args(["init", "-q"])
            .current_dir(proj_dir.path())
            .status()?;
        assert!(git.success());
        let status = call("git.status", serde_json::json!({}), &[])?;
        let text = format!("{}{}", status.result, String::from_utf8_lossy(&status.body));
        assert!(text.contains("note.txt"), "{text}");
        let stats = call("system.stats", serde_json::json!({}), &[])?;
        assert!(stats.result.to_string().contains("memory"));

        let shown = call("project.get", serde_json::json!({}), &[])?.result;
        let patch = serde_json::json!({
            "revision": shown["project"]["revision"],
            "patch": {"name": "e2e-renamed", "env": {"set": {"E2E_MODE": "e2e-value"}, "keep": []}},
        });
        call("project.update", patch, &[])?;
        let shown = call("project.get", serde_json::json!({}), &[])?.result;
        assert_eq!(shown["project"]["name"], "e2e-renamed");
        assert!(shown.to_string().contains("E2E_MODE"));
        assert!(!shown.to_string().contains("e2e-value"));
        // 新终端用上项目的环境变量。
        let (stream, _) = host.open_remote_terminal(
            &plugin_id,
            TerminalOpenReq {
                host_id: host_id.clone(),
                remote_project_id: remote_project_id.clone(),
                mode: TerminalOpenMode::Spawn {
                    tool: "cmd".into(),
                    resume_native_id: None,
                },
                cols: 100,
                rows: 30,
                read_only: false,
            },
        )?;
        let (shell, _rx) = crate::terminal::Session::attach_remote_plugin(stream, 1002)?;
        assert!(shell.input(b"echo [%E2E_MODE%]\r\n".to_vec()));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let text: String = shell.screen().0.iter().map(String::as_str).collect();
            if text.contains("[e2e-value]") {
                break;
            }
            assert!(Instant::now() < deadline, "project env missing: {text}");
            std::thread::sleep(Duration::from_millis(100));
        }
        shell.input(b"exit\r\n".to_vec());
    }

    // 5b. Normal interactive terminal, reader attach, and writer takeover.
    let (stream1, resp1) = host.open_remote_terminal(
        &plugin_id,
        TerminalOpenReq {
            host_id: host_id.clone(),
            remote_project_id: remote_project_id.clone(),
            mode: TerminalOpenMode::Spawn {
                tool: shell.into(),
                resume_native_id: None,
            },
            cols: 100,
            rows: 30,
            read_only: false,
        },
    )?;
    let (sess1, _rx1) = crate::terminal::Session::attach_remote_plugin(stream1, 1000)?;
    assert_eq!(sess1.remote_conn_state(), Some(RemoteConnState::Connected));
    assert_eq!(sess1.remote_role(), Some(RemoteControlRole::Writer));
    assert!(sess1.writable());

    assert!(sess1.input(b"echo REMOTE_E2E_OK_99\r\n".to_vec()));
    let echo_deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let (lines, _) = sess1.screen();
        let text: String = lines.iter().map(String::as_str).collect();
        if text.contains("REMOTE_E2E_OK_99") {
            break;
        }
        assert!(
            Instant::now() < echo_deadline,
            "remote shell did not echo sentinel; screen={text}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // 5c. A view-only open attaches to a running session as a non-writable reader.
    let (ro_stream, ro_resp) = host.open_remote_terminal(
        &plugin_id,
        TerminalOpenReq {
            host_id: host_id.clone(),
            remote_project_id: remote_project_id.clone(),
            mode: TerminalOpenMode::Attach {
                session_id: resp1.session_id.clone(),
                last_acked_seq: 0,
            },
            cols: 100,
            rows: 30,
            read_only: true,
        },
    )?;
    assert!(
        !ro_resp.writable,
        "read_only=true must not grant writer role"
    );
    let (ro_sess, _rx_ro) = crate::terminal::Session::attach_remote_plugin(ro_stream, 1000)?;
    assert_eq!(ro_sess.remote_role(), Some(RemoteControlRole::Reader));
    assert!(!ro_sess.writable());
    drop(ro_sess);

    let (stream2, resp2) = host.open_remote_terminal(
        &plugin_id,
        TerminalOpenReq {
            host_id: host_id.clone(),
            remote_project_id: remote_project_id.clone(),
            mode: TerminalOpenMode::Attach {
                session_id: resp1.session_id.clone(),
                last_acked_seq: 0,
            },
            cols: 100,
            rows: 30,
            read_only: false,
        },
    )?;
    assert!(!resp2.writable);
    let (sess2, _rx2) = crate::terminal::Session::attach_remote_plugin(stream2, 1000)?;
    assert_eq!(sess2.remote_role(), Some(RemoteControlRole::Reader));
    assert!(!sess2.writable());

    assert!(sess2.take_remote_control());
    let take_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if sess2.remote_role() == Some(RemoteControlRole::Writer)
            && sess1.remote_role() == Some(RemoteControlRole::Reader)
        {
            break;
        }
        assert!(
            Instant::now() < take_deadline,
            "control takeover did not flip roles: s1={:?} s2={:?}",
            sess1.remote_role(),
            sess2.remote_role()
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // 6. Verify mention_paths (valid + traversal rejected) and bulk upload + fetch roundtrip.
    let mentions = bridge.call(
        "telemetry.mention_paths",
        serde_json::json!({
            "hostId": host_id,
            "remoteProjectId": remote_project_id,
            "prefix": "",
            "limit": 100
        }),
        Duration::from_secs(5),
    )?;
    assert!(
        mentions["paths"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|p| p == "hello.txt"))
    );
    assert!(
        bridge
            .call(
                "telemetry.mention_paths",
                serde_json::json!({
                    "hostId": host_id,
                    "remoteProjectId": remote_project_id,
                    "prefix": "../outside",
                    "limit": 10
                }),
                Duration::from_secs(5),
            )
            .is_err()
    );

    let png_bytes = b"\x89PNG\r\n\x1a\nhost-e2e-png-data".to_vec();
    let (up_stream, up_ack) = bridge.open_stream(
        "telemetry.upload_attachment",
        serde_json::json!({
            "hostId": host_id,
            "sessionId": resp1.session_id,
            "name": "e2e.png"
        }),
        BULK_WINDOW,
        Duration::from_secs(10),
    )?;
    assert_eq!(up_ack["accepted"], true);
    up_stream.send_data(png_bytes.clone(), FLAG_END_STREAM)?;
    let remote_file = match up_stream.recv()? {
        StreamItem::Data { payload, .. } => {
            let v: serde_json::Value = serde_json::from_slice(&payload)?;
            assert_eq!(v["ok"], true, "{v}");
            v["remotePath"].as_str().unwrap().to_owned()
        }
        StreamItem::Closed(_) => anyhow::bail!("upload stream closed unexpectedly"),
    };
    let ref_key = Path::new(&remote_file)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let (img_stream, _) = bridge.open_stream(
        "telemetry.fetch_transcript_image",
        serde_json::json!({
            "hostId": host_id,
            "remoteProjectId": remote_project_id,
            "sessionId": resp1.session_id,
            "refKey": ref_key
        }),
        BULK_WINDOW,
        Duration::from_secs(10),
    )?;
    let mut fetched = Vec::new();
    while let Ok(item) = img_stream.recv() {
        match item {
            StreamItem::Data { payload, flags } => {
                fetched.extend_from_slice(&payload);
                if flags & FLAG_END_STREAM != 0 {
                    break;
                }
            }
            StreamItem::Closed(_) => break,
        }
    }
    assert_eq!(fetched, png_bytes);

    // 7. Terminate remote session & revoke device; confirm host transitions to auth_revoked.
    let _ = bridge.call(
        "workspace.terminate_session",
        serde_json::json!({ "hostId": host_id, "sessionId": resp1.session_id }),
        Duration::from_secs(5),
    )?;
    let devices_out = run_agent_cli(&["devices", "list"])?;
    let devices: serde_json::Value = serde_json::from_str(&devices_out)?;
    let dev_id = devices[0]["id"].as_str().unwrap().to_owned();
    let _ = run_agent_cli(&["devices", "revoke", &dev_id])?;

    let revoke_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let v = bridge.call(
            "workspace.list_hosts",
            serde_json::json!({}),
            Duration::from_secs(5),
        )?;
        if v["hosts"]
            .as_array()
            .is_some_and(|arr| arr.iter().any(|h| h["state"] == "auth_revoked"))
        {
            break;
        }
        assert!(
            Instant::now() < revoke_deadline,
            "device revocation did not update host state: {v}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }

    // 8. Stop plugin and verify zero remote transcript logs persisted in plugin storage.
    let storage = host.store.storage(&plugin_id)?;
    host.apply(Action::Stop(plugin_id), None, true)?;
    if storage.exists() {
        for entry in fs::read_dir(&storage)?.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            assert!(
                !name.ends_with(".jsonl"),
                "remote transcript must never be written to B-machine disk: {name}"
            );
        }
    }
    Ok(())
}
