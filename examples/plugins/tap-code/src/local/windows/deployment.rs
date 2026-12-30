//! Windows package policy. Never run the new service inside the plugin Job.
pub(crate) mod catalog;
mod prepared;
pub(crate) use prepared::Switch;
mod preview;
mod receipt;
mod release;
mod source;
pub(crate) use source::{SETTINGS, Source, valid_version};
pub(super) mod tools;
use super::{
    TESTED_SHA256,
    configure::{MANAGEMENT_HASH as SCRIPT, deploy_lock, directory, regular},
    known_folder,
};
use anyhow::{Context, Result, bail, ensure};
pub(crate) use release::{CURRENT, PREVIOUS};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use tools::{checked_command, powershell};
use windows_sys::Win32::{
    Storage::FileSystem::{
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
    },
    UI::Shell::{FOLDERID_LocalAppData, FOLDERID_RoamingAppData},
};

pub(crate) fn locked(path: &Path, max: u64) -> Result<File> {
    let file = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    regular(&file)?;
    ensure!(file.metadata()?.len() <= max, UNVERIFIED);
    Ok(file)
}

const INSTANCE: &str = "tap-code";
const REPOSITORY: &str = "tapaixx/tapcode";

pub(crate) struct Pending {
    action: String,
    source: Source,
    previous: Option<String>,
    local: PathBuf,
    roaming: PathBuf,
}

impl Pending {
    pub(crate) fn prepare(action: &str, source: Source) -> Result<Self> {
        source.validate()?;
        let local = known_folder(&FOLDERID_LocalAppData).context("Missing LocalAppData")?;
        let roaming = known_folder(&FOLDERID_RoamingAppData).context("Missing RoamingAppData")?;
        let mut previous = None;
        if action == "stage" {
            ensure!(
                super::discover().is_some(),
                "服务状态已变化，请刷新 / Refresh before staging"
            );
            let root = local.join(INSTANCE);
            validate_marker(&root, INSTANCE)?;
            previous = version(&root)?;
            ensure!(
                previous.is_some() && previous.as_ref() != Some(&source.version),
                "安装已变更 / Installation changed"
            );
        } else if action != "component.check" {
            ensure!(
                super::discover().is_none(),
                "请先停止内核 / Stop Core first"
            );
            previous = preflight(action, &local, &roaming, INSTANCE)?;
            if action == "component.update" {
                ensure!(
                    previous.as_deref() != Some(&source.version),
                    "已安装此版本 / Already installed"
                );
            }
        }
        Ok(Self {
            action: action.to_owned(),
            source,
            previous,
            local,
            roaming,
        })
    }

    pub(crate) fn index(&self, path: &Path, first_install: bool) -> Result<Vec<catalog::Offer>> {
        ensure!(self.action == "component.check", "Unexpected release index");
        catalog::parse(
            &serde_json::from_reader(locked(path, 4 << 20)?)?,
            &self.source.repository,
            first_install,
        )
    }

    pub(crate) fn installing(&self) -> bool {
        self.action == "component.install"
    }

    pub(crate) fn checking(&self) -> bool {
        self.action == "component.check"
    }

    pub(crate) fn request(&self) -> Result<Option<clim_plugin_sdk::Reply>> {
        let asset = if self.action == "component.check" {
            None
        } else {
            let Some(asset) = self.source.github_asset()? else {
                return Ok(None);
            };
            Some(asset)
        };
        Ok(Some(clim_plugin_sdk::Reply::GithubRelease {
            repository: self.source.repository.clone(),
            asset,
        }))
    }

    pub(crate) fn direct(self, english: bool) -> Result<String> {
        if let Some(path) = self.source.local_zip()?.map(Path::to_owned) {
            let _parents = preview::guard_parents(&path)?;
            return self.finish(Some(&path), english);
        }
        let tmp = self.source.download()?.into_temp_path();
        self.finish(Some(&tmp), english)
    }

    pub(crate) fn finish(self, path: Option<&Path>, english: bool) -> Result<String> {
        // Hold the same read-only handle through verification and extraction.
        let file = path.map(|p| locked(p, 128 << 20)).transpose()?;
        ensure!(!self.checking(), "Unexpected package callback");
        ensure!(
            version(&self.local.join(INSTANCE))? == self.previous,
            "下载期间安装状态已变化 / Installation changed during download"
        );
        if self.action == "stage" {
            prepared::stage(
                &self.local,
                self.previous.as_deref().context(UNVERIFIED)?,
                file.context("Missing file")?,
                &self.source,
            )?;
            return Ok(if english {
                "Verified. Confirm the switch to restart."
            } else {
                "已校验并暂存，正在运行的内核未变。确认切换后重启。"
            }
            .into());
        }
        deploy(
            &self.action,
            &self.local,
            &self.roaming,
            INSTANCE,
            file,
            &self.source,
        )?;
        if self.action == "component.update"
            && let Some(previous) = &self.previous
            && let Ok(back) = Switch::new(previous, &self.source.version, self.source.hash())
                .reverse(&self.local.join(INSTANCE))
        {
            back.remember()
                .context("已切换，但回退记录未保存 / Switched; rollback record failed")?;
        }
        let (zh, en) = match self.action.as_str() {
            "component.install" => (
                "内核已安装，请核对监听后启动。",
                "Installed. Check the listener before starting.",
            ),
            "component.update" => (
                "内核版本已核对，请手动启动。",
                "Version verified. Start Core when ready.",
            ),
            "component.uninstall" => (
                "内核已卸载，数据和配置已保留。",
                "Removed Core. Data and configuration retained.",
            ),
            _ => bail!("Unsupported action"),
        };
        Ok(if english { en } else { zh }.into())
    }
}

// This exact local build was verified alongside 656. Allow service operations
// only; it is NOT added to the device-token allowlist.
const LOCAL_BUILD: &str = "pre-0.0.4-fardock.308cf6c";
const LOCAL_IMAGE: &str = "2a7865265d1a7fde92a579e11f5325974dabeec860fa694655e73fe0207b27b9";

const OLD_IMAGE: &str = "60ab3fb8086057c4c6030712a3fd97d63d92de309f1fc3bd1f6958c9d0a4e8cf";
const OLD_SCRIPT: &str = "3e7a98de0d6d6a55248f00ae9a11d2adb80f94e08bfc8341a0e8bed54b207fca";
const UNINSTALL: &str = "6cf2c0848719d46b4cee01d818ed3d139780648b7e1d3252d601ce74f41872fc";
const UNVERIFIED: &str =
    "安装目录或版本未核验，请用官方工具 / Unverified installation; use official tools";

fn exists(path: &Path) -> Result<bool> {
    match path.symlink_metadata() {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}

fn version(root: &Path) -> Result<Option<String>> {
    let pointer = root.join("current.txt");
    if !exists(&pointer)? {
        return Ok(None);
    }
    let mut text = String::new();
    locked(&pointer, 120)?.read_to_string(&mut text)?;
    let name = text.trim();
    ensure!(valid_version(name), UNVERIFIED);
    if !matches!(name, CURRENT | PREVIOUS | LOCAL_BUILD) {
        receipt::load(&root.join("releases").join(name), name)?;
    }
    Ok(Some(name.to_owned()))
}

pub(super) fn checked_image(path: &Path, version: &str) -> Result<File> {
    let dynamic;
    let hash = match version {
        CURRENT => TESTED_SHA256[0],
        LOCAL_BUILD => LOCAL_IMAGE,
        _ => {
            dynamic = receipt::load(path.parent().context(UNVERIFIED)?, version)?;
            &dynamic
        }
    };
    super::verified_image(path, &[hash]).context(UNVERIFIED)
}

fn create(path: &Path) -> Result<()> {
    if !exists(path)? {
        fs::create_dir(path)?;
    }
    directory(path).map(drop)
}

pub(super) fn validate_marker(root: &Path, name: &str) -> Result<()> {
    let marker = locked(&root.join(".tap-code-managed"), 4096).context(UNVERIFIED)?;
    let record: Value = serde_json::from_reader(marker).context(UNVERIFIED)?;
    ensure!(
        record["managedBy"] == "tap-code"
            && record["instance"] == name
            && record["installDir"]
                .as_str()
                .is_some_and(|path| path.eq_ignore_ascii_case(&root.to_string_lossy())),
        UNVERIFIED
    );
    Ok(())
}

fn require_stopped(root: &Path) -> Result<()> {
    let data = root.join("data");
    if exists(&data)? {
        directory(&data)?;
        ensure!(
            !exists(&data.join("server.pid"))?,
            "请先停止服务 / Stop Core first"
        );
    }
    Ok(())
}

fn initialize(path: &Path, data: &[u8]) -> Result<()> {
    if exists(path)? {
        locked(path, 1 << 20)?;
        return Ok(());
    }
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context(UNVERIFIED)?)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(path)?;
    Ok(())
}

fn verify_metadata(folder: &Path, v: &str) -> Result<()> {
    let meta = folder.join("release.json");
    if exists(&meta)? {
        let info: Value = serde_json::from_reader(locked(&meta, 256 << 10)?)?;
        ensure!(
            info["version"] == v && info.get("platform").is_none_or(|p| p == "windows-x64"),
            "版本号或平台不匹配 / Archive release mismatch"
        );
    }
    Ok(())
}

fn verified(folder: &Path, version: &str) -> Result<()> {
    directory(folder)?;
    let dynamic;
    let (expected_image, expected_script) = match version {
        CURRENT => (TESTED_SHA256[0], SCRIPT),
        PREVIOUS => (OLD_IMAGE, OLD_SCRIPT),
        LOCAL_BUILD => (LOCAL_IMAGE, SCRIPT),
        _ => {
            dynamic = receipt::load(folder, version)?;
            (dynamic.as_str(), SCRIPT)
        }
    };
    let mut image = locked(&folder.join("tap-code-server.exe"), 128 << 20)?;
    let mut hash = Sha256::new();
    std::io::copy(&mut image, &mut hash)?;
    let mut text = String::new();
    locked(&folder.join("tap-code.ps1"), 256 << 10)?.read_to_string(&mut text)?;
    let digest = Sha256::digest(
        text.trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .as_bytes(),
    );
    ensure!(
        format!("{:x}", hash.finalize()) == expected_image
            && format!("{digest:x}") == expected_script,
        UNVERIFIED
    );
    Ok(())
}

fn publish(
    local: &Path,
    roaming: &Path,
    root: &Path,
    temp: &Path,
    upgrade: bool,
    target_version: &str,
) -> Result<()> {
    ensure!(valid_version(target_version), UNVERIFIED);
    let target = root.join("releases").join(target_version);
    let reuse = exists(&target)?;
    if reuse {
        // Re-select a retained, verified release; never merge or overwrite a directory.
        ensure!(upgrade, "目标版本已存在，未覆盖 / Target release exists");
        no_links(&target)?;
        verified(&target, target_version)?;
        if target_version != CURRENT {
            receipt::same_package(&target, &temp.join("tap-code"), target_version)?;
        }
    }
    if !reuse {
        fs::rename(temp.join("tap-code"), &target)?;
    }
    let result = switch_pointer(local, roaming, root, temp, upgrade, target_version);
    if !reuse && result.is_err() {
        fs::rename(target, temp.join("tap-code"))?;
    }
    result
}

fn switch_pointer(
    local: &Path,
    roaming: &Path,
    root: &Path,
    temp: &Path,
    upgrade: bool,
    target_version: &str,
) -> Result<()> {
    let target = root.join("releases").join(target_version);
    let current = root.join("current");
    let prepared = temp.join("next");
    let old = temp.join("previous");
    let mut next = tempfile::NamedTempFile::new_in(root)?;
    write!(next, "{target_version}\r\n")?;
    next.as_file().sync_all()?;
    let switch = || -> Result<()> {
        let mut cmd = powershell(local, roaming)?;
        cmd.current_dir(temp).env("CLIM_RELEASE",&target).env("CLIM_LINK",&prepared)
            .args(["-Command","$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:CLIM_LINK -Target $env:CLIM_RELEASE | Out-Null"]);
        checked_command(cmd, "junction")?;
        ensure!(
            prepared.canonicalize()? == target.canonicalize()?,
            UNVERIFIED
        );
        if upgrade {
            fs::rename(&current, &old)?;
        }
        if let Err(e) = fs::rename(&prepared, &current) {
            if upgrade {
                fs::rename(&old, &current)?;
            }
            return Err(e.into());
        }
        if let Err(e) = next.persist(root.join("current.txt")) {
            fs::rename(&current, &prepared)?;
            if upgrade {
                fs::rename(&old, &current)?;
            }
            return Err(e.into());
        }
        Ok(())
    };
    let result = switch();
    // The pointer is already committed. Cleanup must not move the active version away.
    // Remove only junctions themselves before dropping the staging directory.
    for link in [&prepared, &old] {
        if link.symlink_metadata().is_ok() {
            let _ = fs::remove_dir(link);
        }
    }
    result
}

fn no_links(path: &Path) -> Result<()> {
    if !exists(path)? {
        return Ok(());
    }
    let mut dirs = vec![path.to_owned()];
    while let Some(parent) = dirs.pop() {
        directory(&parent)?;
        for entry in fs::read_dir(parent)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            ensure!(
                meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
                UNVERIFIED
            );
            if meta.is_dir() {
                dirs.push(entry.path());
            }
        }
    }
    Ok(())
}

fn remove(local: &Path, roaming: &Path, name: &str, temp: &Path, active: &Path) -> Result<()> {
    let root = local.join(name);
    for dir in ["bin", "pending", "releases", ".pending-delete"] {
        no_links(&root.join(dir))?;
    }
    let mut script = Vec::new();
    locked(&active.join("uninstall.ps1"), 128 << 10)?.read_to_end(&mut script)?;
    ensure!(
        format!("{:x}", Sha256::digest(&script)) == UNINSTALL,
        UNVERIFIED
    );
    // The verified vendor script unregisters its own shim and logon task.
    // Its default also removes server.env. Deny delete sharing for this
    // configuration throughout uninstall; never request -Purge.
    let env = roaming.join(name).join("server.env");
    let _guard = if exists(&env)? {
        Some(locked(&env, 1 << 20)?)
    } else {
        None
    };
    let path = temp.join("uninstall.ps1");
    initialize(&path, &script)?;
    let mut copy = locked(&path, 128 << 10)?;
    let mut verified = Vec::new();
    copy.read_to_end(&mut verified)?;
    ensure!(verified == script, UNVERIFIED);
    let mut cmd = powershell(local, roaming)?;
    cmd.current_dir(temp).arg("-File").arg(&path).args([
        "-Name",
        name,
        "-Yes",
        "-ConfirmName",
        name,
    ]);
    checked_command(cmd, "uninstall")?;
    for target in ["current", "current.txt", "releases", "bin", "pending"] {
        ensure!(
            !exists(&root.join(target))?,
            "卸载未完成 / Removal incomplete"
        );
    }
    directory(&root.join("data"))?;
    Ok(())
}

fn preflight(action: &str, local: &Path, roaming: &Path, name: &str) -> Result<Option<String>> {
    directory(local)?;
    directory(roaming)?;
    let root = local.join(name);
    let config = roaming.join(name);
    if exists(&root)? {
        directory(&root)?;
        if fs::read_dir(&root)?.next().is_some() {
            validate_marker(&root, name)?;
        }
        require_stopped(&root)?;
    }
    if exists(&config)? {
        directory(&config)?;
    }
    let previous = version(&root)?;
    match action {
        "component.install" => ensure!(previous.is_none(), "已安装 / Already installed"),
        "component.update" => ensure!(
            previous.is_some(),
            "没有可用的已核验更新 / No supported update"
        ),
        "component.uninstall" => ensure!(previous.is_some(), "尚未安装 / Not installed"),
        _ => bail!(UNVERIFIED),
    }
    Ok(previous)
}

#[cfg(test)]
pub(super) fn stage_fixture(local: &Path, archive: &Path, from: &str) -> Result<Switch> {
    use std::io::{Seek, SeekFrom};
    let mut zip = zip::ZipArchive::new(locked(archive, 128 << 20)?)?;
    let mut writer = zip::ZipWriter::new(tempfile::tempfile()?);
    let target = "pre-0.0.4-fardock.build.9001";
    for n in 0..zip.len() {
        let entry = zip.by_index(n)?;
        if entry.name() != "tap-code/release.json" {
            writer.raw_copy_file(entry)?;
        }
    }
    writer.start_file(
        "tap-code/release.json",
        zip::write::SimpleFileOptions::default(),
    )?;
    writer.write_all(
        json!({"version":target,"platform":"windows-x64"})
            .to_string()
            .as_bytes(),
    )?;
    let mut file = writer.finish()?;
    file.seek(SeekFrom::Start(0))?;
    let mut sha = Sha256::new();
    std::io::copy(&mut file, &mut sha)?;
    file.rewind()?;
    let mut source = Source {
        version: target.into(),
        digest: "0".repeat(64),
        ..Source::default()
    };
    assert!(prepared::stage(local, from, file.try_clone()?, &source).is_err());
    file.rewind()?;
    source.digest = format!("{:x}", sha.finalize());
    prepared::stage(local, from, file, &source)?;
    let plan = Switch::new(from, target, &source.digest);
    plan.validate(&local.join(INSTANCE))?;
    Ok(plan)
}

#[cfg(test)]
pub(super) fn service_fixture(local: &Path, roaming: &Path, archive: &Path) -> Result<String> {
    let source = match std::env::var("TAP_QA_PIN") {
        Ok(hash) => Source {
            version: std::env::var("TAP_QA_VERSION")?,
            digest: hash,
            url: archive.to_str().context("Expected local ZIP path")?.into(),
            ..Source::default()
        },
        Err(_) => Source {
            url: archive.to_str().context("Expected local ZIP path")?.into(),
            ..Source::default()
        },
    };
    source.validate()?;
    ensure!(source.local_zip()?.is_some(), "Expected local test archive");
    let version = source.version.clone();
    let pending = Pending {
        source,
        previous: None,
        local: local.into(),
        roaming: roaming.into(),
        action: "component.install".into(),
    };
    ensure!(
        pending.request()?.is_none(),
        "Offline install must not use host download"
    );
    pending.direct(true)?;
    Ok(version)
}

#[cfg(test)]
fn change(
    action: &str,
    local: &Path,
    roaming: &Path,
    name: &str,
    archive: Option<File>,
) -> Result<()> {
    deploy(action, local, roaming, name, archive, &Source::default())
}

fn deploy(
    action: &str,
    local: &Path,
    roaming: &Path,
    name: &str,
    archive: Option<File>,
    source: &Source,
) -> Result<()> {
    source.validate()?;
    let previous = preflight(action, local, roaming, name)?;
    let install = action == "component.install";
    let root = local.join(name);
    let config = roaming.join(name);
    let marker = root.join(".tap-code-managed");
    let temp = tempfile::tempdir_in(local)?;
    if action != "component.uninstall" {
        ensure!(
            previous.as_deref() != Some(&source.version),
            "已安装此版本 / Already installed"
        );
        release::extract(
            archive.context("Missing release file")?,
            temp.path(),
            source.hash(),
        )?;
        let extracted = temp.path().join("tap-code");
        verify_metadata(&extracted, &source.version)?;
        if source.version != CURRENT {
            receipt::register(&extracted, source)?;
        }
        verified(&extracted, &source.version)?;
    }
    if install {
        create(&root)?;
        create(&config)?;
        initialize(
            &marker,
            &serde_json::to_vec(&json!({
                "managedBy":"tap-code","version":1,"instance":name,"installDir":root,
                "configDir":config,"dataDir":root.join("data"),"taskName":format!("Tap-Code-{name}")
            }))?,
        )?;
        create(&root.join("data"))?;
        create(&root.join("releases"))?;
    }
    validate_marker(&root, name)?;
    for dir in [&config, &root.join("data"), &root.join("releases")] {
        directory(dir)?;
    }
    let _lock = deploy_lock(&root)?;
    require_stopped(&root)?;
    ensure!(
        previous == version(&root)?,
        "安装状态已变化 / Installation changed"
    );
    if let Some(previous) = previous.as_deref() {
        let active = root.join("releases").join(previous);
        verified(&active, previous)?;
        let current = root.join("current");
        ensure!(
            current.symlink_metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                && current.canonicalize()? == active.canonicalize()?,
            UNVERIFIED
        );
        if action == "component.uninstall" {
            return remove(local, roaming, name, temp.path(), &active);
        }
    } else {
        ensure!(!exists(&root.join("current"))?, UNVERIFIED);
        initialize(
            &config.join("server.env"),
            b"TAP_CODE_LISTEN=127.0.0.1:3001\r\n",
        )?;
        initialize(&root.join("data/update-channel"), b"preview\r\n")?;
    }
    publish(
        local,
        roaming,
        &root,
        temp.path(),
        previous.is_some(),
        &source.version,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires TAP_QA_INDEX and TAP_QA_ARCHIVE for the latest maintained release"]
    fn isolated_first_install_from_index() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let local = dir.path().join("local");
        let roaming = dir.path().join("roaming");
        create(&local)?;
        create(&roaming)?;
        let mut app = crate::App::default();
        let mut pending = Pending {
            action: "component.check".into(),
            source: Source {
                repository: app.updates.repo().into(),
                ..Source::default()
            },
            previous: None,
            local: local.clone(),
            roaming,
        };
        let index = PathBuf::from(std::env::var_os("TAP_QA_INDEX").context("TAP_QA_INDEX")?);
        let zip = PathBuf::from(std::env::var_os("TAP_QA_ARCHIVE").context("TAP_QA_ARCHIVE")?);
        let list = pending.index(&index, true)?;
        app.updates.finish_check(Ok(list));
        let card = app.update_card(None, false, false);
        assert!(
            card.0
                .actions
                .iter()
                .any(|a| a.id == "component.install" && a.confirm)
        );
        pending.action = "component.install".into();
        pending.source = app.updates.target.clone().context("Missing target")?;
        let expected = pending.source.version.clone();
        let Some(clim_plugin_sdk::Reply::GithubRelease {
            repository,
            asset: Some((tag, name)),
        }) = pending.request()?
        else {
            bail!("Missing asset")
        };
        assert_eq!(repository, catalog::FORK);
        assert_eq!(tag, format!("core-{expected}"));
        assert_eq!(
            zip.file_name().and_then(|n| n.to_str()),
            Some(name.as_str())
        );
        pending.finish(Some(&zip), false)?;
        let root = local.join(INSTANCE);
        assert_eq!(version(&root)?.as_ref(), Some(&expected));
        assert!(root.join("current/tap-code-server.exe").is_file());
        assert!(!root.join("data/server.pid").exists());
        fs::remove_dir(root.join("current"))?;
        Ok(())
    }

    #[test]
    fn invalid_downloads_and_changed_installations_leave_no_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let local = temp.path().join("local");
        let roaming = temp.path().join("roaming");
        create(&local)?;
        create(&roaming)?;
        let archive = temp.path().join("untrusted.zip");
        fs::write(&archive, b"not a release")?;
        let pending = || Pending {
            previous: None,
            source: Source::default(),
            local: local.clone(),
            roaming: roaming.clone(),
            action: "component.install".into(),
        };
        let clim_plugin_sdk::Reply::GithubRelease {
            asset: Some((tag, name)),
            repository,
        } = pending().request()?.unwrap()
        else {
            bail!("asset request required")
        };
        assert_eq!(repository, REPOSITORY);
        assert_eq!(tag, format!("core-{CURRENT}"));
        assert_eq!(name, format!("tap-code-core-{CURRENT}-windows-x64.zip"));
        let err = pending().finish(Some(&archive), false).unwrap_err();
        assert!(err.to_string().contains("SHA-256"));
        assert!(!local.join(INSTANCE).exists() && !roaming.join(INSTANCE).exists());
        let root = local.join(INSTANCE);
        let request = pending();
        fs::create_dir(&root)?;
        fs::write(root.join("unmanaged"), b"keep")?;
        assert!(request.finish(Some(&archive), false).is_err());
        assert_eq!(fs::read(root.join("unmanaged"))?, b"keep");
        assert!(!root.join("releases").exists());
        Ok(())
    }

    #[test]
    fn reject_unmanaged_and_unknown_versions_before_network() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("tapqa");
        fs::create_dir(&root)?;
        let sentinel = root.join("keep");
        fs::write(&sentinel, b"private")?;
        for action in [
            "component.install",
            "component.update",
            "component.uninstall",
        ] {
            assert!(change(action, temp.path(), temp.path(), "tapqa", None).is_err());
        }
        fs::write(root.join("current.txt"), "../elsewhere")?;
        assert!(version(&root).is_err());
        assert_eq!(fs::read(&sentinel)?, b"private");
        Ok(())
    }

    #[test]
    fn reject_running_upgrade_before_network() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("tapqa");
        fs::create_dir_all(root.join("data"))?;
        fs::write(
            root.join(".tap-code-managed"),
            json!({
                "managedBy":"tap-code", "instance":"tapqa", "installDir":root
            })
            .to_string(),
        )?;
        fs::write(root.join("current.txt"), PREVIOUS)?;
        fs::write(root.join("data/server.pid"), "not-a-live-process")?;
        let error =
            change("component.update", temp.path(), temp.path(), "tapqa", None).unwrap_err();
        assert!(error.to_string().contains("Stop Core"));
        assert_eq!(version(&root)?.as_deref(), Some(PREVIOUS));
        Ok(())
    }

    #[test]
    fn publication_rolls_back_locked_pointer_and_preserves_previous() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("test tap-code");
        let staging = temp.path().join("staging");
        fs::create_dir_all(root.join("releases"))?;
        fs::create_dir_all(staging.join("tap-code"))?;
        publish(temp.path(), temp.path(), &root, &staging, false, CURRENT)?;
        let old = root.join("releases").join(PREVIOUS);
        fs::remove_dir(root.join("current"))?;
        fs::rename(root.join("releases").join(CURRENT), &old)?;
        let mut cmd = powershell(temp.path(), temp.path())?;
        cmd.env("CLIM_LINK",root.join("current")).env("CLIM_RELEASE",&old).args(["-Command","New-Item -ItemType Junction -Path $env:CLIM_LINK -Target $env:CLIM_RELEASE | Out-Null"]);
        checked_command(cmd, "test junction")?;
        fs::write(root.join("current.txt"), PREVIOUS)?;
        fs::create_dir(staging.join("tap-code"))?;
        let lock = locked(&root.join("current.txt"), 120)?;
        assert!(publish(temp.path(), temp.path(), &root, &staging, true, CURRENT).is_err());
        assert_eq!(root.join("current").canonicalize()?, old.canonicalize()?);
        drop(lock);
        publish(temp.path(), temp.path(), &root, &staging, true, CURRENT)?;
        assert_eq!(version(&root)?.as_deref(), Some(CURRENT));
        assert!(old.is_dir());
        fs::remove_dir(root.join("current"))?;
        Ok(())
    }

    #[test]
    #[ignore = "requires pinned TAP_QA_ARCHIVE and TAP_QA_PREVIOUS archives"]
    fn isolated_upgrade() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let local = temp.path().join("local");
        let roaming = temp.path().join("roaming");
        let root = local.join(INSTANCE);
        let old = root.join("releases").join(PREVIOUS);
        let config = roaming.join(INSTANCE);
        fs::create_dir_all(&old)?;
        fs::create_dir_all(&config)?;
        fs::create_dir(root.join("data"))?;
        fs::write(root.join("data/keep"), b"existing project")?;
        fs::write(config.join("server.env"), b"TAP_CODE_LISTEN=127.0.0.1:3123")?;
        fs::write(
            root.join(".tap-code-managed"),
            json!({
                "managedBy":"tap-code","instance":INSTANCE,"installDir":root
            })
            .to_string(),
        )?;
        // Only emulate the two files required to authenticate the old release.
        // Neither old executable nor management script is run by this test.
        let mut zip = zip::ZipArchive::new(File::open(
            std::env::var_os("TAP_QA_PREVIOUS").context("TAP_QA_PREVIOUS")?,
        )?)?;
        for name in ["tap-code-server.exe", "tap-code.ps1"] {
            let entry = zip.by_name(&format!("tap-code/{name}"))?;
            std::io::copy(
                &mut entry.take(128 << 20),
                &mut File::create(old.join(name))?,
            )?;
        }
        verified(&old, PREVIOUS)?;
        fs::write(root.join("current.txt"), PREVIOUS)?;
        let mut cmd = powershell(&local, &roaming)?;
        cmd.env("CLIM_LINK",root.join("current")).env("CLIM_RELEASE",&old)
           .args(["-Command","New-Item -ItemType Junction -Path $env:CLIM_LINK -Target $env:CLIM_RELEASE | Out-Null"]);
        checked_command(cmd, "fixture")?;
        let archive = std::env::var_os("TAP_QA_ARCHIVE").context("TAP_QA_ARCHIVE")?;
        let pending = Pending {
            previous: Some(PREVIOUS.into()),
            source: Source::default(),
            action: "component.update".into(),
            local,
            roaming,
        };
        pending.finish(Some(Path::new(&archive)), true)?;
        assert_eq!(version(&root)?.as_deref(), Some(CURRENT));
        assert_eq!(
            root.join("current").canonicalize()?,
            root.join("releases").join(CURRENT).canonicalize()?
        );
        assert!(old.join("tap-code-server.exe").is_file());
        assert_eq!(fs::read(root.join("data/keep"))?, b"existing project");
        assert_eq!(
            fs::read(config.join("server.env"))?,
            b"TAP_CODE_LISTEN=127.0.0.1:3123"
        );
        assert!(!root.join("data/server.pid").exists());
        fs::remove_dir(root.join("current"))?;
        Ok(())
    }

    #[test]
    #[ignore = "requires TAP_QA_ARCHIVE pointing to the pinned official archive"]
    fn isolated_install() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let local = temp.path().join("local");
        let roaming = temp.path().join("roaming");
        create(&local)?;
        create(&roaming)?;
        let zip = File::open(std::env::var_os("TAP_QA_ARCHIVE").context("TAP_QA_ARCHIVE")?)?;
        // Even the vendor task lookup must never name the user's instance.
        let name = format!("tapqa-{:x}", std::time::UNIX_EPOCH.elapsed()?.as_nanos());
        change("component.install", &local, &roaming, &name, Some(zip))?;
        let root = local.join(&name);
        validate_marker(&root, &name)?;
        assert_eq!(version(&root)?.as_deref(), Some(CURRENT));
        assert!(root.join("current/tap-code-server.exe").is_file());
        assert!(!root.join("data/server.pid").exists());
        let env = roaming.join(&name).join("server.env");
        let saved = fs::read(&env)?;
        let data = root.join("data/keep");
        fs::write(&data, b"private")?;
        change("component.uninstall", &local, &roaming, &name, None)?;
        assert_eq!(version(&root)?, None);
        assert_eq!(fs::read(&env)?, saved);
        assert_eq!(fs::read(&data)?, b"private");
        Ok(())
    }
}
