//! 随主程序附带的插件，目前是内置主题。首次启动时装好并启用，之后和自己安装的插件一样，可以停用、卸载。
//! 源码在独立的插件仓库，这里只嵌入打包结果，见 `assets/README.md`。
//! 安装时走与本地安装相同的校验；不带签名，因此不会获得原生插件的权限。
use super::{Action, Kind, Manifest, host::Host, package, registry::present, trust::Origin};
use anyhow::{Context, Result};
use semver::Version;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Cursor, Write},
    path::Path,
    sync::LazyLock,
};
use tempfile::NamedTempFile;

pub(super) struct Bundle {
    pub id: &'static str,
    pub version: &'static str,
    pub package: &'static [u8],
}

pub(super) const BUNDLES: &[Bundle] = &[Bundle {
    id: "cli-manager.themes",
    version: "1.0.0",
    package: include_bytes!("../../assets/plugins/cli-manager.themes.fdplug"),
}];

pub(crate) fn includes(id: &str) -> bool {
    BUNDLES.iter().any(|bundle| bundle.id == id)
}

/// 这份清单就是当前随主程序附带的那一份。
pub(crate) fn embedded(manifest: &Manifest) -> bool {
    static MANIFESTS: LazyLock<Vec<Manifest>> = LazyLock::new(|| {
        let ids = BUNDLES.iter().map(|bundle| bundle.id);
        ids.filter_map(|id| self::manifest(id).ok()).collect()
    });
    MANIFESTS.contains(manifest)
}

/// 曾随主程序附带、现已改从插件市场安装的原生包。它们没有签名，只按指纹认出已经装好的旧版，
/// 让它不开开发者模式也能继续用，并能换成官方签名版。新版本都有签名，不要再往这里加。
struct Past {
    id: &'static str,
    version: &'static str,
    /// `manifest.json` 原始字节的 SHA-256。
    manifest: &'static str,
    /// 清单里登记的入口程序 SHA-256。
    program: &'static str,
}

const PAST: &[Past] = &[
    Past {
        id: "fardock.clim-remote",
        version: "0.1.4",
        manifest: "36c79959dfe4077512cf7b24d8cbe0a1c77ec72eb8b2f91cfaa7ba18b00db13b",
        program: "9ee15cb91e7ff6611dcd1dc5829818631115a2c53272218a23cc3e4b539efa93",
    },
    Past {
        id: "fardock.clim-remote",
        version: "0.1.5",
        manifest: "da5744a2a5dae9e9475b058c9b487367a7b8f968ecf74f597ded06f43dc2d6a7",
        program: "06a5f33bcc48193b08c7fc6878fbe9364dd3b31beb8384645aa404d7b1fed29a",
    },
    Past {
        id: "fardock.clim-remote",
        version: "0.1.6",
        manifest: "883d34d5a55792b92a4162be70ba1f905a6857475ee406821e39b202fba1b909",
        program: "74371ecaa7b77c67cb77df008bb23d462a8682e982913807edf142d6e454de8e",
    },
    Past {
        id: "fardock.clim-remote",
        version: "0.1.7",
        manifest: "3e32aa89447e54cd414296e8191d0302c1a5757b95e772bd7f84666012ddbb8e",
        program: "fd6711d451feb3888d19ee8e280f541d89f3e4c75c690cc55e7e2c613b1c4576",
    },
    Past {
        id: "fardock.clim-remote",
        version: "0.1.8",
        manifest: "5380b33bb65ec47e1d0cd95c346408a99719212961867db077a31bb8250606f9",
        program: "1cdee632ae106af86a2f66c0063c7701df1642f4d346e470e73cc96c21c20d7d",
    },
    Past {
        id: "fardock.clim-remote",
        version: "0.1.9",
        manifest: "a2244419dc10d8755905152ac50c62d9d69058920403ffa65443a5ba0877ef21",
        program: "d3ab5f33a1ed732f534b29723ce939f38b1f9ef256d17907d09fdf3a24a423d9",
    },
    Past {
        id: "fardock.clim-remote",
        version: "0.1.10",
        manifest: "90e4047f64d96e7be24c17c25be996098a3757215e5b0eda40444bdec070f273",
        program: "eec6c981d0e403f9777c810819f5c32362d2e67e7db343253cd7fe5669401b0e",
    },
];

#[cfg(test)]
thread_local! {
    /// 测试用的旧附带包，只对当前线程有效。
    static FIXTURES: std::cell::RefCell<Vec<Past>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn past(matches: impl Fn(&Past) -> bool) -> bool {
    #[cfg(test)]
    if FIXTURES.with_borrow(|list| list.iter().any(&matches)) {
        return true;
    }
    PAST.iter().any(matches)
}

/// 登记里的这一份是旧版主程序附带的。运行前还会用 [`formerly_bundled_bytes`] 核对磁盘上的清单。
pub(crate) fn formerly_bundled(manifest: &Manifest) -> bool {
    manifest.kind == Kind::Native
        && past(|known| {
            known.id == manifest.id
                && known.version == manifest.version
                && manifest.files.get(&manifest.entry).map(String::as_str) == Some(known.program)
        })
}

pub(super) fn formerly_bundled_bytes(raw: &[u8]) -> bool {
    let digest = format!("{:x}", Sha256::digest(raw));
    past(|known| known.manifest == digest)
}

#[cfg(test)]
pub(super) fn remember_past(raw: &[u8]) -> Result<()> {
    let manifest: Manifest = serde_json::from_slice(raw)?;
    let keep = |text: &str| -> &'static str { Box::leak(text.to_owned().into_boxed_str()) };
    let past = Past {
        id: keep(&manifest.id),
        version: keep(&manifest.version),
        manifest: keep(&format!("{:x}", Sha256::digest(raw))),
        program: keep(&manifest.files[&manifest.entry]),
    };
    FIXTURES.with_borrow_mut(|list| list.push(past));
    Ok(())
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
            if seen.get(bundle.id).is_some_and(|v| v == bundle.version) {
                continue;
            }
            self.offer(bundle, !seen.contains_key(bundle.id))?;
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
                Origin::UnsignedData == item.origin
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
        if fresh {
            self.apply(Action::Enable(bundle.id.into()), None, true)?;
        }
        Ok(())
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

    /// 远程插件改从市场安装后，旧的处理记录不影响启动，也不会再装上它。
    #[test]
    fn a_ledger_entry_of_a_plugin_no_longer_bundled_is_harmless() -> Result<()> {
        let data = tempfile::tempdir()?;
        let host = open(data.path())?;
        fs::write(
            host.store.root.join(LEDGER),
            format!(r#"{{"{ID}":"1.0.0","fardock.clim-remote":"0.1.9"}}"#),
        )?;
        let host = open(data.path())?;
        assert_eq!(host.items().len(), BUNDLES.len());
        assert_eq!(state(&host), Some(true));
        Ok(())
    }

    #[test]
    fn past_fingerprints_are_complete_and_never_cover_signed_data_plugins() {
        for known in PAST {
            assert!(Version::parse(known.version).is_ok() && !includes(known.id));
            for hash in [known.manifest, known.program] {
                assert!(hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()));
            }
        }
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
                Some((true, bundle.version))
            );
        }
        Ok(())
    }
}
