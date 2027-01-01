//! 随主程序附带的插件。首次启动时装好，是否直接启用由 [`Bundle::enabled`] 决定。
//! 这里只嵌入打包结果，来源与更新步骤见 `assets/README.md`。
//! 安装时走与本地安装相同的校验。原生包不带签名，只有清单与内嵌包完全一致的那一份免开发者模式，
//! 清单列出每个文件的 SHA-256，所以换掉程序或改动清单都不再算附带插件。
use super::{Action, Kind, Manifest, host::Host, package, registry::present, trust::Origin};
use anyhow::{Context, Result};
use semver::Version;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Read, Write},
    path::Path,
    sync::LazyLock,
};
use tempfile::NamedTempFile;

pub(super) struct Bundle {
    pub id: &'static str,
    pub version: &'static str,
    pub package: &'static [u8],
    /// 首次装好后直接启用。默认停用的始终留在列表里，等用户自己打开。
    pub enabled: bool,
}

pub(super) const BUNDLES: &[Bundle] = &[
    Bundle {
        id: "cli-manager.themes",
        version: "1.0.0",
        package: include_bytes!("../../assets/plugins/cli-manager.themes.fdplug"),
        enabled: true,
    },
    // 原生程序，目前只有 Windows x64 的包。
    #[cfg(all(windows, target_arch = "x86_64"))]
    Bundle {
        id: "fardock.clim-remote",
        version: "0.1.10",
        package: include_bytes!("../../assets/plugins/fardock.clim-remote.fdplug"),
        enabled: false,
    },
];

/// 各内嵌包的清单：原始字节与解析结果。
static MANIFESTS: LazyLock<Vec<(Vec<u8>, Manifest)>> = LazyLock::new(|| {
    let read = |bundle: &Bundle| -> Result<_> {
        let mut raw = Vec::new();
        zip::ZipArchive::new(Cursor::new(bundle.package))?
            .by_name(package::MANIFEST)?
            .read_to_end(&mut raw)?;
        let manifest = serde_json::from_slice(&raw)?;
        Ok((raw, manifest))
    };
    BUNDLES.iter().filter_map(|b| read(b).ok()).collect()
});

/// 这份清单就是随主程序附带的那一份。
pub(crate) fn genuine(manifest: &Manifest) -> bool {
    MANIFESTS.iter().any(|(_, known)| known == manifest)
}

pub(super) fn genuine_bytes(raw: &[u8]) -> bool {
    MANIFESTS.iter().any(|(known, _)| known == raw)
}

pub(crate) fn includes(id: &str) -> bool {
    BUNDLES.iter().any(|bundle| bundle.id == id)
}

/// 对话模式曾是附带插件，现在是主程序自己的功能。
const RETIRED: &str = "cli-manager.conversation";

/// 每个附带插件最后处理过的版本。有记录却没安装，就是用户卸载的，不再装回来。
const LEDGER: &str = "bundled.json";
const MAX_LEDGER: u64 = 64 * 1024;

/// 旧的对话模式插件留下的开关与设置。
pub(crate) struct Former {
    pub enabled: bool,
    pub values: BTreeMap<String, Value>,
}

/// 只读取，不校验登记里的其他内容。没装过这个插件时返回 None。
pub(crate) fn former(data: &Path) -> Option<Former> {
    let root = data.join("plugins");
    let read = |name: &str, max| -> Option<Value> {
        let file = package::open(&root.join(name)).ok()?;
        serde_json::from_slice(&package::read_limited(file, max).ok()?).ok()
    };
    let registry = read("registry.json", super::registry::MAX_REGISTRY)?;
    let mut records = registry["records"].as_array()?.iter();
    if let Some(record) = records.find(|r| r["manifest"]["id"] == RETIRED) {
        return Some(Former {
            enabled: record["enabled"] == true,
            values: serde_json::from_value(record["values"].clone()).unwrap_or_default(),
        });
    }
    // 处理过却没有登记，是用户卸载的。
    read(LEDGER, MAX_LEDGER)?.get(RETIRED)?;
    Some(Former {
        enabled: false,
        values: BTreeMap::new(),
    })
}

/// 直接读出内嵌包的清单，供插件登记读完之前使用。
pub(crate) fn manifest(id: &str) -> Result<Manifest> {
    let bundle = BUNDLES
        .iter()
        .find(|bundle| bundle.id == id)
        .context("no such bundled plugin")?;
    let mut zip = zip::ZipArchive::new(Cursor::new(bundle.package))?;
    Ok(serde_json::from_reader(zip.by_name(package::MANIFEST)?)?)
}

impl Host {
    pub(super) fn install_bundled(&mut self) -> Result<()> {
        let path = self.store.root.join(LEDGER);
        let mut seen: BTreeMap<String, String> = match present(&path)? {
            true => {
                serde_json::from_slice(&package::read_limited(package::open(&path)?, MAX_LEDGER)?)
                    .context("附带插件记录无效 / Invalid bundled plugin record")?
            }
            false => BTreeMap::new(),
        };
        self.retire_conversation()?;
        // 连同记录一起去掉，退回旧版时会重新装上。
        if seen.remove(RETIRED).is_some() {
            self.remember(&seen)?;
        }
        for bundle in BUNDLES {
            let handled = seen.get(bundle.id).is_some_and(|v| v == bundle.version);
            // 默认停用的没有别的安装途径，不在登记里就补回来，仍是停用。
            let missing = !bundle.enabled && self.registry.find(bundle.id).is_err();
            if handled && !missing {
                continue;
            }
            self.offer(bundle, missing || !seen.contains_key(bundle.id))?;
            seen.insert(bundle.id.into(), bundle.version.into());
            self.remember(&seen)?;
        }
        Ok(())
    }

    fn remember(&self, seen: &BTreeMap<String, String>) -> Result<()> {
        let mut file = NamedTempFile::new_in(self.store.subdir("staging")?)?;
        file.write_all(&serde_json::to_vec_pretty(seen)?)?;
        file.as_file().sync_all()?;
        file.persist(self.store.root.join(LEDGER))?;
        Ok(())
    }

    /// 它的设置在主程序启动时已经带走，见 [`former`]。
    fn retire_conversation(&mut self) -> Result<()> {
        if self.registry.find(RETIRED).is_err() {
            return Ok(());
        }
        match self.apply(Action::Uninstall(RETIRED.into()), None, true) {
            // 登记已经去掉，只是有改动过的文件没删，不必每次启动都提示。
            Err(_) if self.registry.find(RETIRED).is_err() => Ok(()),
            result => result,
        }
    }

    fn offer(&mut self, bundle: &Bundle, first: bool) -> Result<()> {
        let installed = self
            .items()
            .into_iter()
            .find(|item| item.manifest.id == bundle.id);
        let fresh = installed.is_none();
        let wanted = match installed {
            // 用户换成了签名版或更新的版本，不去动它。
            Some(item) => {
                matches!(item.origin, Origin::UnsignedData | Origin::Developer)
                    && Version::parse(bundle.version)? > Version::parse(&item.manifest.version)?
            }
            None => first,
        };
        if !wanted {
            return Ok(());
        }
        let path = self
            .store
            .subdir("staging")?
            .join(format!("bundled-{}.fdplug", std::process::id()));
        fs::write(&path, bundle.package)?;
        let preview = self.inspect(&path);
        let _ = fs::remove_file(&path);
        self.apply(Action::Install, Some(preview?), true)?;
        // 升级时保留用户原来的启用状态。
        if fresh && bundle.enabled {
            self.apply(Action::Enable(bundle.id.into()), None, true)?;
        }
        Ok(())
    }

    /// 随主程序启动已启用的附带原生插件，电脑重启后不用再进来点一次。
    /// 失败记在插件状态里，可在列表中重试，不影响其他插件。
    pub(super) fn start_bundled(&mut self) {
        for bundle in BUNDLES {
            let enabled = self.registry.find(bundle.id).is_ok_and(|r| r.enabled);
            if enabled && self.starts_when_enabled(bundle.id) {
                let _ = self.apply(Action::Start(bundle.id.into()), None, true);
            }
        }
    }

    /// 附带的原生插件启用后直接运行，不必再去点一次启动。
    pub(super) fn starts_when_enabled(&self, id: &str) -> bool {
        self.registry
            .find(id)
            .is_ok_and(|r| r.manifest.kind == Kind::Native && genuine(&r.manifest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::registry::Store;

    const ID: &str = "cli-manager.themes";

    fn open(data: &Path) -> Result<Host> {
        let mut host = Host::load(Store::new(data, None))?;
        host.install_bundled()?;
        Ok(host)
    }

    fn state(host: &Host) -> Option<bool> {
        host.items()
            .into_iter()
            .find(|item| item.manifest.id == ID)
            .map(|item| item.enabled)
    }

    #[test]
    fn it_is_ready_on_first_start_and_choices_made_later_are_kept() -> Result<()> {
        let data = tempfile::tempdir()?;
        assert_eq!(state(&open(data.path())?), Some(true));

        let mut host = open(data.path())?;
        host.apply(Action::Disable(ID.into()), None, true)?;
        let mut host = open(data.path())?;
        assert_eq!(state(&host), Some(false));

        host.apply(Action::Uninstall(ID.into()), None, true)?;
        assert_eq!(state(&open(data.path())?), None);
        Ok(())
    }

    #[test]
    fn an_older_copy_is_upgraded_without_being_switched_on() -> Result<()> {
        let data = tempfile::tempdir()?;
        let mut host = open(data.path())?;
        host.apply(Action::Disable(ID.into()), None, true)?;
        fs::write(
            host.store.root.join(LEDGER),
            format!(r#"{{"{ID}":"0.9.0"}}"#),
        )?;
        // 版本相同，只补记录，不重装也不改状态。
        assert_eq!(state(&open(data.path())?), Some(false));
        assert!(fs::read_to_string(host.store.root.join(LEDGER))?.contains(BUNDLES[0].version));

        // 早先卸载过的，换了新版本也不装回来。
        let mut host = open(data.path())?;
        host.apply(Action::Uninstall(ID.into()), None, true)?;
        fs::write(
            host.store.root.join(LEDGER),
            format!(r#"{{"{ID}":"0.9.0"}}"#),
        )?;
        assert_eq!(state(&open(data.path())?), None);
        Ok(())
    }

    /// 装过对话模式插件的数据目录：登记、包文件和处理记录都和旧版写的一样。
    fn with_former(data: &Path, enabled: bool) -> Result<Store> {
        use sha2::{Digest, Sha256};
        let store = Store::new(data, None);
        let mut host = Host::load(Store::new(data, None))?;
        host.install_bundled()?;
        let entry = r#"{"title":"Conversation"}"#;
        let manifest = serde_json::json!({
            "id":RETIRED,"name":"Conversation","type":"declarative","version":"1.1.0",
            "target":"universal","apiVersion":1,"entry":"conversation.json",
            "files":{"conversation.json":format!("{:x}", Sha256::digest(entry))},
            "requires":["terminal.conversation.v1"],
            "contributes":{
                "commands":[{"id":"toggle","title":"Switch","action":{"view":"conversation"}}],
                "settings":[{"key":"startInChat","title":"Start","default":true},
                            {"key":"showPet","title":"Pet","default":true}]
            }
        });
        let dir = store.root.join("installed").join(RETIRED).join("1.1.0");
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("conversation.json"), entry)?;
        fs::write(dir.join(package::MANIFEST), manifest.to_string())?;
        let path = store.root.join("registry.json");
        let mut registry: Value = serde_json::from_slice(&fs::read(&path)?)?;
        let record = serde_json::json!({
            "origin":"UnsignedData","manifest":manifest,"enabled":enabled,
            "values":{"showPet":false},"previous":null
        });
        registry["records"]
            .as_array_mut()
            .context("records")?
            .insert(0, record);
        fs::write(&path, registry.to_string())?;
        let ledger = format!(r#"{{"{RETIRED}":"1.1.0","{ID}":"{}"}}"#, BUNDLES[0].version);
        fs::write(store.root.join(LEDGER), ledger)?;
        Ok(store)
    }

    #[test]
    fn the_former_conversation_plugin_hands_over_its_settings_and_leaves() -> Result<()> {
        use crate::settings::Conversation;
        for enabled in [true, false] {
            let data = tempfile::tempdir()?;
            assert_eq!(Conversation::from_plugin(data.path()), None);
            let store = with_former(data.path(), enabled)?;
            assert_eq!(
                Conversation::from_plugin(data.path()),
                Some(Conversation {
                    enabled,
                    pet: false,
                    ..Default::default()
                })
            );
            let host = open(data.path())?;
            assert!(host.registry.find(RETIRED).is_err());
            assert_eq!(state(&host), Some(true));
            assert!(!store.root.join("installed").join(RETIRED).exists());
            assert!(!fs::read_to_string(store.root.join(LEDGER))?.contains(RETIRED));
            assert_eq!(Conversation::from_plugin(data.path()), None);
        }
        Ok(())
    }

    #[test]
    fn an_uninstalled_or_edited_conversation_plugin_is_handled_too() -> Result<()> {
        use crate::settings::Conversation;
        // 卸载过的：只剩处理记录，保持关闭。
        let data = tempfile::tempdir()?;
        let store = with_former(data.path(), true)?;
        let mut host = Host::load(Store::new(data.path(), None))?;
        host.apply(Action::Uninstall(RETIRED.into()), None, true)?;
        assert!(Conversation::from_plugin(data.path()).is_some_and(|v| !v.enabled));
        open(data.path())?;
        assert_eq!(Conversation::from_plugin(data.path()), None);

        // 包文件被改过：登记照样去掉，文件留着，不影响其他插件。
        let data = tempfile::tempdir()?;
        with_former(data.path(), true)?;
        let entry = Path::new("plugins/installed")
            .join(RETIRED)
            .join("1.1.0/conversation.json");
        fs::write(data.path().join(&entry), "{}")?;
        let host = open(data.path())?;
        assert!(host.registry.find(RETIRED).is_err());
        assert_eq!(state(&host), Some(true));
        assert!(data.path().join(entry).exists());
        drop(store);
        Ok(())
    }

    /// 换了包却忘了改版本号时，在这里失败，否则已安装的用户收不到更新。
    #[test]
    fn declared_versions_match_the_embedded_packages() -> Result<()> {
        let data = tempfile::tempdir()?;
        let items = open(data.path())?.items();
        assert_eq!(items.len(), BUNDLES.len());
        for bundle in BUNDLES {
            let item = items.iter().find(|item| item.manifest.id == bundle.id);
            assert_eq!(
                item.map(|item| (item.enabled, item.manifest.version.as_str())),
                Some((bundle.enabled, bundle.version))
            );
        }
        Ok(())
    }

    /// 内嵌的原生包和仓库里的源码要是同一个版本，改了源码记得重新打包。
    #[test]
    fn native_packages_match_the_versions_in_the_source_tree() -> Result<()> {
        let sources = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/plugins");
        let mut versions = BTreeMap::new();
        for dir in fs::read_dir(sources)? {
            if let Ok(text) = fs::read(dir?.path().join("plugin.json")) {
                let source: Value = serde_json::from_slice(&text)?;
                versions.insert(source["id"].to_string(), source["version"].clone());
            }
        }
        for bundle in BUNDLES {
            if manifest(bundle.id)?.kind == Kind::Native {
                let id = Value::from(bundle.id).to_string();
                assert_eq!(versions.get(&id), Some(&Value::from(bundle.version)));
            }
        }
        Ok(())
    }

    #[cfg(all(windows, target_arch = "x86_64"))]
    mod native {
        use super::*;
        use crate::plugins::{Status, registry::Registry, trust::Change};

        fn bundle() -> &'static Bundle {
            BUNDLES.iter().find(|b| !b.enabled).unwrap()
        }

        /// 与主程序启动时一样：先给出界面上下文，再装好附带插件。
        fn open(data: &Path) -> Result<Host> {
            let mut host = Host::load(Store::new(data, None))?;
            host.present(crate::plugins::presentation::Presentation {
                lang: crate::model::Language::Chinese,
                theme: crate::style::Theme::new(false),
                font: "Segoe UI".into(),
                size: 13,
            });
            host.install_bundled()?;
            Ok(host)
        }

        fn item(host: &Host) -> Option<crate::plugins::Item> {
            let mut items = host.items().into_iter();
            items.find(|item| item.manifest.id == bundle().id)
        }

        fn write(path: &Path, change: impl Fn(&mut Value)) -> Result<()> {
            let mut value = serde_json::from_slice(&fs::read(path)?)?;
            change(&mut value);
            Ok(fs::write(path, serde_json::to_vec(&value)?)?)
        }

        #[test]
        fn it_waits_in_the_list_and_runs_once_enabled_without_developer_mode() -> Result<()> {
            let data = tempfile::tempdir()?;
            let mut host = open(data.path())?;
            assert_eq!(item(&host).map(|i| i.status), Some(Status::Disabled));
            assert!(!host.store.local.developer);

            // 只监听本机的空闲端口，不碰局域网。
            let port = std::net::TcpListener::bind("127.0.0.1:0")?
                .local_addr()?
                .port();
            fs::write(
                host.store.storage(bundle().id)?.join("agent_prefs.json"),
                format!(r#"{{"bindIp":"127.0.0.1","port":{port}}}"#),
            )?;
            host.apply(Action::Enable(bundle().id.into()), None, true)?;
            assert!(matches!(item(&host).unwrap().status, Status::Running(_)));

            // 重新打开主程序后自动恢复运行；停用后不再启动。
            drop(host);
            let mut host = open(data.path())?;
            assert!(!matches!(item(&host).unwrap().status, Status::Running(_)));
            host.start_bundled();
            assert!(matches!(item(&host).unwrap().status, Status::Running(_)));

            // 开关开发者模式不影响它。
            for on in [true, false] {
                host.apply(Action::Trust(Change::Developer(on)), None, true)?;
                assert!(matches!(item(&host).unwrap().status, Status::Running(_)));
            }
            host.apply(Action::Disable(bundle().id.into()), None, true)?;
            host.start_bundled();
            assert_eq!(item(&host).map(|i| i.status), Some(Status::Disabled));
            Ok(())
        }

        #[test]
        fn it_comes_back_disabled_after_being_removed() -> Result<()> {
            let data = tempfile::tempdir()?;
            let mut host = open(data.path())?;
            host.apply(Action::Uninstall(bundle().id.into()), None, true)?;
            assert!(item(&host).is_none());
            assert_eq!(item(&open(data.path())?).map(|i| i.enabled), Some(false));
            Ok(())
        }

        #[test]
        fn a_changed_program_or_manifest_is_not_trusted() -> Result<()> {
            let data = tempfile::tempdir()?;
            let mut host = open(data.path())?;
            let dir = host.store.root.join("installed").join(bundle().id);
            let dir = dir.join(bundle().version);
            let enable = || Action::Enable(bundle().id.into());

            // 只换程序。
            let exe = dir.join(&item(&host).unwrap().manifest.entry);
            let original = fs::read(&exe)?;
            let mut other = original.clone();
            other.push(0);
            fs::write(&exe, &other)?;
            assert!(host.apply(enable(), None, true).is_err());
            fs::write(&exe, &original)?;

            // 程序、清单和登记一起改成自洽的另一份，等同于任意未签名插件。
            let hash = {
                use sha2::{Digest, Sha256};
                format!("{:x}", Sha256::digest(&other))
            };
            let entry = item(&host).unwrap().manifest.entry;
            fs::write(&exe, &other)?;
            write(&dir.join(package::MANIFEST), |m| {
                m["files"][&entry] = hash.clone().into()
            })?;
            write(&host.store.root.join("registry.json"), |r| {
                for record in r["records"].as_array_mut().unwrap() {
                    if record["manifest"]["id"] == bundle().id {
                        record["manifest"]["files"][&entry] = hash.clone().into();
                    }
                }
            })?;
            let mut host = Host::load(Store::new(data.path(), None))?;
            assert!(matches!(item(&host).unwrap().status, Status::Blocked(_)));
            assert!(host.apply(enable(), None, true).is_err());
            Ok(())
        }

        /// 旧版无论是以前按开发者模式装的，还是上一版主程序附带的，升级后都保留启用状态和插件数据，
        /// 没有开发者模式也能用。
        #[test]
        fn an_older_install_is_upgraded_in_place() -> Result<()> {
            for (enabled, developer) in [(true, true), (true, false), (false, false)] {
                let data = tempfile::tempdir()?;
                let host = open(data.path())?;
                let root = host.store.root.clone();
                let saved = host.store.storage(bundle().id)?.join("devices.json");
                fs::write(&saved, "{}")?;
                drop(host);
                let old = |m: &mut Value| m["version"] = "0.1.0".into();
                let installed = root.join("installed").join(bundle().id);
                fs::rename(installed.join(bundle().version), installed.join("0.1.0"))?;
                write(&installed.join("0.1.0").join(package::MANIFEST), old)?;
                write(&root.join("registry.json"), |r| {
                    for record in r["records"].as_array_mut().unwrap() {
                        if record["manifest"]["id"] == bundle().id {
                            old(&mut record["manifest"]);
                            record["enabled"] = enabled.into();
                        }
                    }
                })?;
                write(&root.join(LEDGER), |seen| {
                    seen.as_object_mut().unwrap().remove(bundle().id);
                })?;
                fs::write(
                    root.join("trust.json"),
                    format!(r#"{{"developer":{developer},"keys":[]}}"#),
                )?;

                let mut host = open(data.path())?;
                let now = item(&host).unwrap();
                assert_eq!(now.manifest.version, bundle().version);
                assert_eq!(now.enabled, enabled);
                assert!(saved.exists());
                assert_eq!(now.previous.is_some(), developer);
                host.apply(Action::Trust(Change::Developer(false)), None, true)?;
                let now = item(&host).unwrap();
                assert_eq!(now.enabled, enabled);
                assert!(!matches!(now.status, Status::Blocked(_)));
                // 旧版不是附带的那一份，没有开发者模式就不能回退过去。
                assert!(now.previous.is_none());
            }
            Ok(())
        }

        /// 登记沿用原有的来源写法，退回旧版主程序时插件列表仍能读取。
        #[test]
        fn the_registry_stays_readable_for_older_releases() -> Result<()> {
            let data = tempfile::tempdir()?;
            let host = open(data.path())?;
            assert_eq!(item(&host).unwrap().origin, Origin::Developer);
            let _: Registry = host.store.load()?;
            Ok(())
        }
    }
}
