//! The atomic registry replacement is the commit point. A version is immutable once
//! installed. Only package directories are retired; storage/ is never part of an update.
use super::{
    Manifest, package,
    trust::{self, Key, LocalTrust, Origin},
};
use crate::{files::text_buffer::identity, local_fs::local_drive_metadata};
use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};

pub(super) const MAX_REGISTRY: u64 = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    #[serde(default, skip_serializing_if = "Origin::legacy")]
    pub origin: Origin,
    pub manifest: Manifest,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub values: std::collections::BTreeMap<String, Value>,
    pub previous: Option<Manifest>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registry {
    schema: u32,
    pub records: Vec<Record>,
}

impl Record {
    fn check_origin(&self, origin: Origin) -> Result<()> {
        ensure!(
            trust::succeeds(&self.manifest.id, self.origin, origin),
            "签名来源变化，请先卸载旧版 / Signer changed; uninstall first"
        );
        Ok(())
    }
    pub fn settings(&self) -> std::collections::BTreeMap<String, Value> {
        let mut values: std::collections::BTreeMap<_, _> = self
            .manifest
            .contributes
            .settings
            .iter()
            .map(|s| {
                (
                    s.key.clone(),
                    self.values.get(&s.key).unwrap_or(&s.default).clone(),
                )
            })
            .collect();
        if self.manifest.shares_activity() {
            values.insert(
                super::AGENT_ACTIVITY.to_owned(),
                self.activity_granted().into(),
            );
        }
        if self.manifest.writes_projects() {
            let granted = self.values.get(super::PROJECTS_WRITE) == Some(&Value::Bool(true));
            values.insert(super::PROJECTS_WRITE.to_owned(), granted.into());
        }
        values
    }
    pub(super) fn activity_granted(&self) -> bool {
        self.manifest.shares_activity()
            && self
                .values
                .get(super::AGENT_ACTIVITY)
                .and_then(Value::as_bool)
                == Some(true)
    }

    fn accepts(&self, key: &str, value: &Value) -> bool {
        if key == super::AGENT_ACTIVITY {
            self.manifest.shares_activity() && value.is_boolean()
        } else if key == super::PROJECTS_WRITE {
            self.manifest.writes_projects() && value.is_boolean()
        } else {
            self.manifest
                .contributes
                .settings
                .iter()
                .any(|s| s.key == key && s.accepts(value))
        }
    }

    fn retain_compatible_settings(&mut self) {
        // Version changes revoke consent. A renamed option or narrower range uses the new default.
        self.values.retain(|k, v| {
            !consent(k)
                && self
                    .manifest
                    .contributes
                    .settings
                    .iter()
                    .any(|s| &s.key == k && s.accepts(v))
        });
    }
}

/// 由用户单独授权的键，不随插件设置一起修改、重置或保留到新版本。
fn consent(key: &str) -> bool {
    matches!(key, super::AGENT_ACTIVITY | super::PROJECTS_WRITE)
}

impl Default for Registry {
    fn default() -> Self {
        Self {
            schema: 1,
            records: Vec::new(),
        }
    }
}

impl Registry {
    pub fn find(&self, id: &str) -> Result<&Record> {
        self.records
            .iter()
            .find(|r| r.manifest.id == id)
            .context("插件未安装 / Plugin not installed")
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == 1 && self.records.len() <= 512,
            "插件注册表版本或数量无效"
        );
        let mut ids = HashSet::new();
        for record in &self.records {
            let current = &record.manifest;
            package::validate_stored(current)?;
            ensure!(
                record
                    .values
                    .iter()
                    .all(|(key, value)| record.accepts(key, value)),
                "设置键或值无效 / Invalid setting key or value"
            );
            ensure!(ids.insert(&current.id), "插件注册表存在重复 ID");
            if let Some(old) = &record.previous {
                package::validate_stored(old)?;
                upgrade(old, current)?;
            }
        }
        Ok(())
    }
}

fn upgrade(old: &Manifest, new: &Manifest) -> Result<()> {
    ensure!(
        old.id == new.id && old.kind == new.kind,
        "不能更改插件身份或类型 / Plugin identity or type changed"
    );
    ensure!(
        old.version != new.version,
        "同版替换请先停止并卸载插件（保留插件数据），再安装本地包 / For the same version, stop and uninstall the plugin first. Plugin data is retained."
    );
    ensure!(
        Version::parse(&new.version)?
            .cmp_precedence(&Version::parse(&old.version)?)
            .is_gt(),
        "只能安装更高版本 / A newer version is required"
    );
    Ok(())
}

pub(crate) struct Preview {
    pub origin: Origin,
    manifest: Manifest,
    staged: TempDir,
    pub source: String,
}

impl std::ops::Deref for Preview {
    type Target = Manifest;
    fn deref(&self) -> &Manifest {
        &self.manifest
    }
}

pub(super) struct Store {
    pub(super) root: PathBuf,
    pub(super) local: LocalTrust,
    pub(super) trusted: Option<Key>,
    pub(super) community: Option<Key>,
    /// 以前的官方公钥。只用来说明旧安装为什么不能启动，以及干净地卸载它。
    pub(super) retired: Option<Key>,
}

pub(super) fn present(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

pub(super) fn directory(path: &Path) -> Result<()> {
    ensure!(
        local_drive_metadata(path).is_some_and(|m| m.is_dir()),
        "插件目录不可用或包含链接 / Unsafe plugin directory"
    );
    Ok(())
}

pub(super) fn create(path: &Path) -> Result<()> {
    if !present(path)? {
        fs::create_dir(path)?;
    }
    directory(path)
}

// Windows can keep an image section mapped briefly after the process has exited.
// Only retry OS file-use errors, never integrity failures or registry mutations.
fn after_exit(mut operation: impl FnMut() -> Result<()>) -> Result<()> {
    #[cfg(windows)]
    for delay in [15, 30, 60, 120, 240] {
        use windows_sys::Win32::Foundation::{
            ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION,
            ERROR_USER_MAPPED_FILE,
        };
        match operation() {
            Err(e)
                if matches!(
                    e.downcast_ref::<std::io::Error>()
                        .and_then(std::io::Error::raw_os_error)
                        .map(|v| v as u32),
                    Some(
                        ERROR_ACCESS_DENIED
                            | ERROR_LOCK_VIOLATION
                            | ERROR_SHARING_VIOLATION
                            | ERROR_USER_MAPPED_FILE
                    )
                ) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(delay))
            }
            result => return result,
        }
    }
    operation()
}

#[cfg(all(windows, test))]
#[test]
fn retirement_retries_mapped_images_but_never_retries_integrity_failures() {
    let mut calls = 0;
    after_exit(|| {
        calls += 1;
        if calls == 1 {
            return Err(std::io::Error::from_raw_os_error(1224).into());
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(calls, 2);
    let err = after_exit(|| {
        calls += 1;
        anyhow::bail!("hash mismatch")
    });
    assert!(err.is_err());
    assert_eq!(calls, 3);
}

impl Store {
    pub fn new(data: &Path, trusted: Option<[u8; 32]>) -> Self {
        Self {
            root: data.join("plugins"),
            trusted,
            community: None,
            retired: None,
            local: LocalTrust::default(),
        }
    }

    pub(super) fn subdir(&self, name: &str) -> Result<PathBuf> {
        directory(self.root.parent().context("missing data directory")?)?;
        create(&self.root)?;
        let dir = self.root.join(name);
        create(&dir)?;
        Ok(dir)
    }

    pub fn storage(&self, id: &str) -> Result<PathBuf> {
        package::validate_id(id)?;
        let path = self.subdir("storage")?.join(id);
        create(&path)?;
        Ok(path)
    }

    fn version(&self, m: &Manifest) -> PathBuf {
        self.root.join("installed").join(&m.id).join(&m.version)
    }

    pub fn load(&self) -> Result<Registry> {
        if !present(&self.root)? {
            return Ok(Registry::default());
        }
        directory(&self.root)?;
        let path = self.root.join("registry.json");
        if !present(&path)? {
            return Ok(Registry::default());
        }
        ensure!(
            local_drive_metadata(&path).is_some_and(|m| m.is_file() && m.len() <= MAX_REGISTRY),
            "插件注册表无效 / Invalid registry file"
        );
        let file = File::open(path)?;
        ensure!(!identity(&file)?.1, "拒绝硬链接的插件注册表");
        let mut bytes = Vec::new();
        file.take(MAX_REGISTRY + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() as u64 <= MAX_REGISTRY, "插件注册表过大");
        let registry: Registry = serde_json::from_slice(&bytes)
            .context("无法解析插件注册表 / Invalid plugin registry")?;
        registry.validate()?;
        Ok(registry)
    }

    pub(super) fn commit(&self, current: &mut Registry, next: Registry) -> Result<()> {
        next.validate()?;
        let bytes = serde_json::to_vec_pretty(&next)?;
        ensure!(bytes.len() as u64 <= MAX_REGISTRY, "插件注册表过大");
        directory(&self.root)?;
        let mut file = NamedTempFile::new_in(&self.root)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        // The workspace holds the single writer lock. Also detect external edits.
        ensure!(
            self.load()? == *current,
            "插件列表已变化，请刷新 / Registry changed; refresh first"
        );
        file.persist(self.root.join("registry.json"))?;
        *current = next;
        Ok(())
    }

    fn trust(&self) -> package::Trust<'_> {
        package::Trust {
            official: self.trusted.as_ref(),
            community: self.community.as_ref(),
            local: Some(&self.local),
        }
    }

    fn signed_by_retired(&self, m: &Manifest, origin: Origin) -> bool {
        let trust = package::Trust {
            official: self.retired.as_ref(),
            ..Default::default()
        };
        matches!(origin, Origin::Official | Origin::Legacy)
            && self.retired.is_some()
            && self.check_files(m, origin, trust).is_ok()
    }

    pub fn checked(&self, m: &Manifest, origin: Origin) -> Result<PathBuf> {
        m.compatible()?;
        self.local.allow(origin, m)?;
        self.trust_current()?;
        self.check_files(m, origin, self.trust()).map_err(|error| {
            if self.signed_by_retired(m, origin) {
                return error.context(
                    "此插件使用旧签名，请卸载后从插件市场重新安装（保留插件数据） / Signed with the former key. Uninstall it and install it again from the marketplace. Plugin data is kept.",
                );
            }
            error
        })
    }

    fn check_files(
        &self,
        m: &Manifest,
        origin: Origin,
        trust: package::Trust<'_>,
    ) -> Result<PathBuf> {
        package::validate_stored(m)?;
        let dir = self.version(m);
        let (verified, actual) = package::verify(&dir, trust)?;
        ensure!(
            verified == *m && origin.matches(actual),
            "插件与注册表不符 / Plugin manifest changed"
        );
        Ok(dir.join(&m.entry))
    }

    pub fn inspect(&self, current: &Registry, path: &Path) -> Result<Preview> {
        self.inspect_with(current, path, self.trust(), None)
    }

    /// 在线目录里的包只能由目录自己的签名者授权，不看本地信任设置。
    pub(super) fn inspect_market(
        &self,
        path: &Path,
        origin: Origin,
        signature: Option<&str>,
    ) -> Result<Preview> {
        let trust = match origin {
            Origin::Official => package::Trust {
                official: self.trusted.as_ref(),
                ..Default::default()
            },
            Origin::Community => package::Trust {
                community: self.community.as_ref(),
                ..Default::default()
            },
            _ => self.trust(),
        };
        self.inspect_with(&Registry::default(), path, trust, signature)
    }

    fn inspect_with(
        &self,
        current: &Registry,
        path: &Path,
        trust: package::Trust<'_>,
        signature: Option<&str>,
    ) -> Result<Preview> {
        let staged = tempfile::Builder::new()
            .prefix("install-")
            .tempdir_in(self.subdir("staging")?)?;
        let (manifest, origin) = package::unpack(path, staged.path(), trust, signature)?;
        if let Ok(old) = current.find(&manifest.id) {
            upgrade(&old.manifest, &manifest)?;
            old.check_origin(origin)?;
        }
        Ok(Preview {
            origin,
            manifest,
            staged,
            source: path.display().to_string(),
        })
    }

    // Run before interrupting a live process, and recheck at the commit boundary.
    pub(super) fn verify_preview(&self, preview: &Preview) -> Result<()> {
        self.trust_current()?;
        preview.compatible()?;
        let (verified, actual) = package::verify(preview.staged.path(), self.trust())?;
        ensure!(
            verified == preview.manifest && preview.origin == actual,
            "预览后插件内容已变化 / Staged package changed"
        );
        Ok(())
    }

    /// 返回不再需要的旧版本，由调用方在新版本确认可用后清理。
    pub fn install(
        &self,
        current: &mut Registry,
        preview: Preview,
    ) -> Result<Vec<(Manifest, Origin)>> {
        self.verify_preview(&preview)?;
        let Preview {
            origin,
            manifest,
            staged,
            ..
        } = preview;
        let mut next = current.clone();
        let mut record = Record {
            origin,
            manifest,
            enabled: false,
            values: Default::default(),
            previous: None,
        };
        let mut retired = Vec::new();
        if let Some(index) = next
            .records
            .iter()
            .position(|r| r.manifest.id == record.manifest.id)
        {
            let old = next.records.remove(index);
            upgrade(&old.manifest, &record.manifest)?;
            old.check_origin(origin)?;
            record.enabled = old.enabled;
            record.values = old.values;
            record.retain_compatible_settings();
            retired.extend(old.previous.map(|m| (m, old.origin)));
            if old.origin.matches(origin) {
                record.previous = Some(old.manifest);
            } else {
                // 换了签名来源，旧版本按新来源验不过签，不能留作回退。
                retired.push((old.manifest, old.origin));
            }
        }
        let parent = self.subdir("installed")?.join(&record.manifest.id);
        create(&parent)?;
        let destination = self.version(&record.manifest);
        // A crash between the directory rename and registry replacement may leave an
        // orphan. Reuse it only if the freshly selected package verifies identically.
        let orphan = present(&destination)?;
        if orphan {
            self.checked(&record.manifest, record.origin)?;
        } else {
            fs::rename(staged.path(), &destination)?;
        }
        next.records.push(record);
        next.records
            .sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        if let Err(error) = self.commit(current, next) {
            if !orphan {
                fs::rename(destination, staged.path()).context("安装未注册，无法撤回暂存目录")?;
            }
            return Err(error);
        }
        // The previous registry must remain fully restorable until startup succeeds.
        Ok(retired)
    }

    pub fn enable(&self, current: &mut Registry, id: &str, enabled: bool) -> Result<()> {
        let mut next = current.clone();
        let record = next
            .records
            .iter_mut()
            .find(|r| r.manifest.id == id)
            .context("插件未安装")?;
        if enabled {
            self.checked(&record.manifest, record.origin)?;
        }
        record.enabled = enabled;
        self.commit(current, next)
    }

    pub fn configure(
        &self,
        current: &mut Registry,
        id: &str,
        key: &str,
        value: bool,
    ) -> Result<()> {
        self.write_setting(current, id, key, Value::Bool(value))
    }

    pub fn set_field(
        &self,
        current: &mut Registry,
        id: &str,
        key: &str,
        value: Value,
    ) -> Result<()> {
        ensure!(
            !consent(key),
            "不能通过表单修改授权 / Consent is not a form field"
        );
        self.write_setting(current, id, key, value)
    }

    fn write_setting(
        &self,
        current: &mut Registry,
        id: &str,
        key: &str,
        value: Value,
    ) -> Result<()> {
        let mut next = current.clone();
        let r = next
            .records
            .iter_mut()
            .find(|r| r.manifest.id == id)
            .context("Plugin not installed")?;
        ensure!(
            r.enabled && r.accepts(key, &value),
            "设置不可用或值无效 / Setting unavailable or invalid value"
        );
        r.values.insert(key.into(), value);
        self.commit(current, next)
    }

    pub fn reset_fields(&self, current: &mut Registry, id: &str) -> Result<()> {
        let mut next = current.clone();
        let r = next
            .records
            .iter_mut()
            .find(|r| r.manifest.id == id)
            .context("Plugin not installed")?;
        ensure!(r.enabled, "设置不可用 / Setting unavailable");
        r.values.retain(|k, _| consent(k));
        self.commit(current, next)
    }

    pub fn rollback(&self, current: &mut Registry, id: &str) -> Result<()> {
        let mut next = current.clone();
        let record = next
            .records
            .iter_mut()
            .find(|r| r.manifest.id == id)
            .context("Plugin not installed")?;
        let previous = record
            .previous
            .take()
            .context("无可回退版本 / No previous version")?;
        self.checked(&previous, record.origin)?;
        let origin = record.origin;
        let retired = std::mem::replace(&mut record.manifest, previous);
        record.enabled = false;
        record.retain_compatible_settings();
        self.commit(current, next)?;
        self.retire(&retired, origin)
            .context("回退完成，未删除无法核验的文件 / Rolled back; unverified files retained")
    }

    pub(super) fn retire(&self, m: &Manifest, origin: Origin) -> Result<()> {
        let dir = self.version(m);
        if !present(&dir)? {
            return Ok(());
        }
        // Never recursively delete a user-supplied directory. Reject unexpected entries,
        // hard links and modified packages; move verified content to a private directory.
        let retired = tempfile::Builder::new()
            .prefix("remove-")
            .tempdir_in(self.subdir("staging")?)?;
        let staged = retired.path().join("package");
        after_exit(|| {
            // For removal only, verify against the original pin even after revocation.
            let local = LocalTrust {
                developer: origin == Origin::Developer,
                keys: match origin {
                    Origin::User(k) => vec![k],
                    _ => vec![],
                },
            };
            let trust = package::Trust {
                local: Some(&local),
                ..self.trust()
            };
            if let Err(error) = self.check_files(m, origin, trust)
                && !self.signed_by_retired(m, origin)
            {
                return Err(error);
            }
            fs::rename(&dir, &staged).context("无法移入卸载暂存区 / Could not stage removal")
        })?;
        after_exit(|| {
            if present(&staged)? {
                directory(&staged)?;
                fs::remove_dir_all(&staged).context("暂存文件仍被占用 / Staged files are busy")?;
            }
            Ok(())
        })?;
        retired.close()?;
        Ok(())
    }

    pub fn uninstall(&self, current: &mut Registry, id: &str) -> Result<()> {
        let mut next = current.clone();
        let index = next
            .records
            .iter()
            .position(|r| r.manifest.id == id)
            .context("插件未安装")?;
        let removed = next.records.remove(index);
        self.commit(current, next)?;
        let mut warning = None;
        for version in std::iter::once(removed.manifest).chain(removed.previous) {
            if let Err(e) = self.retire(&version, removed.origin) {
                warning = Some(e);
            }
        }
        if let Some(e) = warning {
            return Err(e.context(
                "已注销，未删除无法核验的插件文件 / Unregistered; unverified files retained",
            ));
        }
        let _ = fs::remove_dir(self.root.join("installed").join(id));
        Ok(())
    }
}

#[test]
fn form_values_persist_reset_and_drop_stale_overrides_without_granting() -> Result<()> {
    use serde_json::json;
    let root = tempfile::tempdir()?;
    let store = Store::new(root.path(), None);
    fs::create_dir(&store.root)?;
    let id = "example.settings";
    let entry = format!("bin/test{}", std::env::consts::EXE_SUFFIX);
    let manifest = serde_json::from_value(json!({
        "id":id, "name":"Form", "type":"native","apiVersion":1,"version":"1.0.0",
        "target":package::target(), "entry":entry, "files":{(entry.clone()):"0".repeat(64)},
        "requires":["settings.form.v1","host.context.v1","host.services.v1",
            "remote.bridge.v1","remote.workspace.v1"],
        "optional":["agent.activity.v1","workspace.projects.write.v1"],"permissions":["agent.activity"],
        "contributes":{"settings":[
            {"key":"compact","title":"Compact","default":false},
            {"key":"size","title":"Size","default":8,"min":2,"max":12,"step":2},
            {"key":"mode","title":"Mode","default":"dark","options":[
                {"value":"dark","title":"Dark"},{"value":"light","title":"Light"}]}
        ]}
    }))?;
    let record = Record {
        origin: Origin::Developer,
        manifest,
        enabled: true,
        values: Default::default(),
        previous: None,
    };
    let mut registry = Registry::default();
    store.commit(
        &mut registry,
        Registry {
            records: vec![record],
            ..Default::default()
        },
    )?;
    for (key, value) in [
        ("bad", json!(true)),
        ("size", json!(9)),
        ("mode", json!("unknown")),
        (super::AGENT_ACTIVITY, json!(true)),
        (super::PROJECTS_WRITE, json!(true)),
    ] {
        assert!(store.set_field(&mut registry, id, key, value).is_err());
    }
    assert!(!registry.find(id)?.activity_granted());
    assert_eq!(registry.find(id)?.settings()[super::PROJECTS_WRITE], false);
    store.configure(&mut registry, id, super::AGENT_ACTIVITY, true)?;
    store.configure(&mut registry, id, super::PROJECTS_WRITE, true)?;
    store.configure(&mut registry, id, "compact", true)?;
    store.set_field(&mut registry, id, "size", json!(12))?;
    store.set_field(&mut registry, id, "mode", json!("light"))?;
    let mut reopened = store.load()?;
    let values = reopened.find(id)?.settings();
    assert_eq!(values["size"], 12);
    assert_eq!(values["mode"], "light");
    assert_eq!(values["compact"], json!(true));
    let mut updated = reopened.find(id)?.clone();
    updated.manifest.contributes.settings[1].max = Some(10);
    updated.retain_compatible_settings();
    assert!(!updated.activity_granted());
    assert_eq!(updated.settings()[super::PROJECTS_WRITE], false);
    assert_eq!(updated.settings()["size"], 8);
    assert_eq!(updated.settings()["mode"], "light");
    store.reset_fields(&mut reopened, id)?;
    let reopened = store.load()?;
    assert!(reopened.find(id)?.activity_granted());
    let values = reopened.find(id)?.settings();
    assert_eq!(values[super::PROJECTS_WRITE], true);
    assert_eq!(values["size"], 8);
    assert_eq!(values["mode"], "dark");
    assert_eq!(values["compact"], json!(false));
    Ok(())
}
