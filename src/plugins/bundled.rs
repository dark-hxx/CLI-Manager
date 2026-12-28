//! 随主程序附带的插件。首次启动时装好并启用，之后和自己安装的插件一样，可以停用、卸载。
//! 包由 `plugin-sdk/plugin.py pack` 生成，走与本地安装相同的校验；不带签名，因此不会获得原生插件的权限。
use super::{Action, host::Host, trust::Origin};
use anyhow::{Context, Result};
use semver::Version;
use std::{collections::BTreeMap, fs, io::Write};
use tempfile::NamedTempFile;

pub(super) struct Bundle {
    pub id: &'static str,
    pub version: &'static str,
    pub package: &'static [u8],
}

pub(super) const BUNDLES: &[Bundle] = &[
    Bundle {
        id: "cli-manager.conversation",
        version: "1.0.0",
        package: include_bytes!("../../assets/plugins/cli-manager.conversation.fdplug"),
    },
    Bundle {
        id: "cli-manager.themes",
        version: "1.0.0",
        package: include_bytes!("../../assets/plugins/cli-manager.themes.fdplug"),
    },
];

/// 每个附带插件最后处理过的版本。有记录却没安装，就是用户卸载的，不再装回来。
const LEDGER: &str = "bundled.json";
const MAX_LEDGER: u64 = 64 * 1024;

impl Host {
    pub(super) fn install_bundled(&mut self) -> Result<()> {
        let path = self.store.root.join(LEDGER);
        let mut seen: BTreeMap<String, String> = match super::registry::present(&path)? {
            true => serde_json::from_slice(&super::package::read_limited(
                super::package::open(&path)?,
                MAX_LEDGER,
            )?)
            .context("附带插件记录无效 / Invalid bundled plugin record")?,
            false => BTreeMap::new(),
        };
        for bundle in BUNDLES {
            if seen.get(bundle.id).is_some_and(|v| v == bundle.version) {
                continue;
            }
            self.offer(bundle, !seen.contains_key(bundle.id))?;
            seen.insert(bundle.id.into(), bundle.version.into());
            let mut file = NamedTempFile::new_in(self.store.subdir("staging")?)?;
            file.write_all(&serde_json::to_vec_pretty(&seen)?)?;
            file.as_file().sync_all()?;
            file.persist(&path)?;
        }
        Ok(())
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
    use super::{super::Manifest, *};
    use crate::plugins::registry::Store;
    use std::path::Path;

    const ID: &str = "cli-manager.conversation";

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

    /// 改了插件源码却忘了重新打包时，在这里失败。
    #[test]
    fn the_embedded_packages_match_their_sources() -> Result<()> {
        let sources = [
            (
                include_str!("../../plugin-store/plugins/cli-manager.conversation/plugin.json"),
                include_str!(
                    "../../plugin-store/plugins/cli-manager.conversation/locales/zh-CN.json"
                ),
            ),
            (
                include_str!("../../plugin-store/plugins/cli-manager.themes/plugin.json"),
                include_str!("../../plugin-store/plugins/cli-manager.themes/locales/zh-CN.json"),
            ),
        ];
        assert_eq!(sources.len(), BUNDLES.len());
        let data = tempfile::tempdir()?;
        let items = open(data.path())?.items();
        for (bundle, (source, zh)) in BUNDLES.iter().zip(sources) {
            let packed = &items
                .iter()
                .find(|item| item.manifest.id == bundle.id)
                .unwrap()
                .manifest;
            let mut source: serde_json::Value = serde_json::from_str(source)?;
            source["target"] = "universal".into();
            source["files"] = serde_json::to_value(&packed.files)?;
            let source: Manifest = serde_json::from_value(source)?;
            assert_eq!(source.id, bundle.id);
            assert_eq!(source.version, bundle.version);
            assert_eq!(source.version, packed.version);
            assert_eq!(source.description, packed.description);
            assert_eq!(source.requires, packed.requires);
            assert_eq!(source.contributes, packed.contributes);
            let locales = serde_json::to_string(&packed.meta.locales)?;
            let zh: BTreeMap<String, String> = serde_json::from_str(zh)?;
            for text in zh.values() {
                assert!(locales.contains(text.as_str()), "{text}");
            }
        }
        Ok(())
    }
}
