//! 只处理用户选择的本机文件，不读 CLI 配置和项目目录，不写工作区原件。

use crate::{local_fs::local_drive_metadata, model::Settings, provider::platform};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

const LIMIT: usize = 8 * 1024 * 1024;
const LEGACY_HEADER: &str = "FarDock local backup v1\n";
const HEADER: &str = "CLI-Manager local backup v1\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Issue {
    Location,
    Io,
    Format,
    Protection,
    TooLarge,
}

impl From<std::io::Error> for Issue {
    fn from(_: std::io::Error) -> Self {
        Self::Io
    }
}

fn metadata(path: &Path) -> Result<std::fs::Metadata, Issue> {
    local_drive_metadata(path).ok_or(Issue::Location)
}

pub(super) fn directory(path: PathBuf) -> Result<PathBuf, Issue> {
    if !metadata(&path)?.is_dir() {
        return Err(Issue::Location);
    }
    Ok(path)
}

pub(super) fn create(dir: PathBuf, prefs: &Settings) -> Result<PathBuf, Issue> {
    let dir = directory(dir)?;
    prefs.validate().map_err(|_| Issue::Format)?;
    // 同一个标识也写入 DPAPI 保护范围，防止把其他用途的密文误当作工作区。
    let mut plain = Zeroizing::new(HEADER.as_bytes().to_vec());
    let mut snapshot = prefs.clone();
    snapshot.strip_proxy_credentials();
    serde_json::to_writer(&mut *plain, &snapshot).map_err(|_| Issue::Format)?;
    if plain.len() > LIMIT {
        return Err(Issue::TooLarge);
    }
    let text = std::str::from_utf8(&plain).map_err(|_| Issue::Format)?;
    let protected = platform::protect(text).map_err(|_| Issue::Protection)?;
    drop(plain);
    if protected.len() + HEADER.len() > LIMIT {
        return Err(Issue::TooLarge);
    }
    let now = jiff::Zoned::now();
    let file = dir.join(format!(
        "CLI-Manager-{}.climanager",
        now.strftime("%Y%m%d-%H%M%S-%6f")
    ));
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(HEADER.as_bytes())?;
    tmp.write_all(&protected)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(&file).map_err(|_| Issue::Io)?;
    Ok(file)
}

pub(super) fn read(file: &Path) -> Result<Settings, Issue> {
    if !file.extension().is_some_and(|ext| {
        ext.eq_ignore_ascii_case("climanager") || ext.eq_ignore_ascii_case("fardock")
    }) {
        return Err(Issue::Format);
    }
    let info = metadata(file)?;
    if !info.is_file() {
        return Err(Issue::Location);
    }
    if info.len() > LIMIT as u64 {
        return Err(Issue::TooLarge);
    }
    let mut bytes = Vec::new();
    File::open(file)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(Issue::TooLarge);
    }
    // Both the outer marker and decrypted header must identify the same format.
    let (header, encrypted) = [HEADER, LEGACY_HEADER]
        .into_iter()
        .find_map(|header| {
            bytes
                .strip_prefix(header.as_bytes())
                .map(|data| (header, data))
        })
        .ok_or(Issue::Format)?;
    if encrypted.is_empty() {
        return Err(Issue::Format);
    }
    let plain = platform::unprotect(encrypted).map_err(|_| Issue::Protection)?;
    let json = plain.strip_prefix(header).ok_or(Issue::Format)?;
    decode(json.as_bytes())
}

fn decode(bytes: &[u8]) -> Result<Settings, Issue> {
    // 普通 workspace.json 支持早期缺字段的配置。这里必须拒绝 {} 一类伪快照，
    // 不能把“导入了空对象”变成“清空所有配置”。
    let raw: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Issue::Format)?;
    if raw["version"].as_u64().is_none_or(|v| v < 6)
        || !["projects", "folders", "order", "providers", "templates"]
            .iter()
            .all(|&key| raw[key].is_array())
    {
        return Err(Issue::Format);
    }
    drop(raw);
    let mut settings = Settings::from_bytes(bytes).map_err(|_| Issue::Format)?;
    settings.strip_proxy_credentials();
    Ok(settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    #[cfg(windows)]
    fn encrypted_snapshots_are_distinct_and_tampering_does_not_change_the_original() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("workspace.json");
        let mut prefs = Settings::default();
        let id = prefs.select(root.path().join("synthetic-project-private"));
        prefs.save(&file).unwrap();
        let original = fs::read(&file).unwrap();
        let dir = root.path().join("本地 备份");
        fs::create_dir(&dir).unwrap();
        let first = create(dir.clone(), &prefs).unwrap();
        prefs.remove(id);
        let second = create(dir, &prefs).unwrap();
        assert_ne!(first, second);
        assert_eq!(read(&first).unwrap().last, Some(id));
        assert!(read(&second).unwrap().projects.is_empty());
        let mut bytes = fs::read(&first).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("synthetic-project-private"));
        bytes[HEADER.len()] ^= 1;
        fs::write(&first, &bytes).unwrap();
        assert!(read(&first).is_err());
        assert_eq!(fs::read(&file).unwrap(), original);
    }

    #[cfg(windows)]
    #[test]
    fn backup_discards_proxy_credentials_on_export_and_import() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Settings::default();
        let id = prefs.select(dir.path().to_owned());
        let rule = serde_json::json!({"Custom":{"url":"http://localhost:8080", "bypass":".lan", "sealed":[10,20]}});
        prefs.project_mut(id).unwrap().proxy = serde_json::from_value(rule.clone()).unwrap();
        prefs.connections =
            serde_json::from_value(serde_json::json!({"cli":{"codex":rule},"global":rule}))
                .unwrap();
        let file = create(dir.path().to_owned(), &prefs).unwrap();
        let bytes = fs::read(&file).unwrap();
        assert!(
            !platform::unprotect(&bytes[HEADER.len()..])
                .unwrap()
                .contains("\"sealed\"")
        );
        let original = serde_json::to_string(&prefs).unwrap();
        assert_eq!(original.matches("\"sealed\"").count(), 3);
        let restored = serde_json::to_string(&decode(original.as_bytes()).unwrap()).unwrap();
        assert!(!restored.contains("\"sealed\""));
        assert_eq!(restored.matches("http://localhost:8080").count(), 3);
    }

    #[cfg(windows)]
    #[test]
    fn encrypted_v6_backup_upgrades_through_the_workspace_reader() {
        let root = tempfile::tempdir().unwrap();
        let mut legacy = serde_json::to_value(Settings::default()).unwrap();
        legacy["version"] = serde_json::json!(6);
        let old = format!("{HEADER}{legacy}");
        let file = root.path().join("previous.climanager");
        let mut data = HEADER.as_bytes().to_vec();
        data.extend(platform::protect(&old).unwrap());
        fs::write(&file, data).unwrap();
        let restored = read(&file).unwrap();
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["version"],
            crate::model::VERSION
        );
        restored.validate().unwrap();
        let old_name = root.path().join("old.fardock");
        fs::copy(&file, &old_name).unwrap();
        read(&old_name).unwrap();
        let encrypted = platform::protect(&format!("{LEGACY_HEADER}{legacy}")).unwrap();
        fs::write(&old_name, [LEGACY_HEADER.as_bytes(), &encrypted].concat()).unwrap();
        read(&old_name).unwrap().validate().unwrap();
        fs::write(&old_name, [HEADER.as_bytes(), &encrypted].concat()).unwrap();
        assert_eq!(read(&old_name).unwrap_err(), Issue::Format);
    }

    #[test]
    fn import_rejects_invalid_files_and_inconsistent_settings() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("test.climanager");
        assert!(read(&file).is_err());
        fs::write(&file, b"{}").unwrap();
        assert_eq!(read(&file).unwrap_err(), Issue::Format);
        File::create(&file)
            .unwrap()
            .set_len(LIMIT as u64 + 1)
            .unwrap();
        assert_eq!(read(&file).unwrap_err(), Issue::TooLarge);
        assert!(directory(file).is_err());
        assert!(directory(PathBuf::from(".")).is_err());
        assert!(decode(b"{}").is_err());
        let mut prefs = Settings::default();
        prefs.select(root.path().to_owned());
        prefs.order.clear();
        assert!(decode(&serde_json::to_vec(&prefs).unwrap()).is_err());
        assert_eq!(
            create(root.path().to_owned(), &prefs).unwrap_err(),
            Issue::Format
        );
    }

    #[test]
    fn decode_accepts_current_and_legacy_backups_with_removed_extensions() {
        let root = tempfile::tempdir().unwrap();
        let mut prefs = Settings::default();
        let id = prefs.select(root.path().to_owned());
        let current = serde_json::to_vec(&prefs).unwrap();
        assert!(decode(&current).unwrap().project(id).is_some());
        let mut legacy = serde_json::to_value(&prefs).unwrap();
        legacy["extensions"] = serde_json::json!({"mcp": {"mcpServers": {}}, "skills": []});
        let restored = decode(&serde_json::to_vec(&legacy).unwrap()).unwrap();
        assert!(restored.project(id).is_some());
    }
}
