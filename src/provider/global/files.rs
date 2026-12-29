//! CLI Home 本机事务。预览只读；写前保存原件及目标指纹，逐文件复核并原子发布。
//! 中断后只允许将确认属于本次事务的文件恢复至原件，不自动覆盖外部编辑。
use crate::{
    local_fs,
    model::{Language, Tool},
    provider::platform,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{collections::BTreeMap, fs::File, io, path::Path};
use zeroize::Zeroizing;

pub(crate) type Contents = BTreeMap<String, String>;
const LIMIT: usize = 1024 * 1024;
const BACKUP_LIMIT: usize = local_fs::CODEX_PROFILE_LIMIT;

struct Home<'a> {
    dir: &'a Path,
    tool: Tool,
    lang: Language,
    names: &'static [&'static str],
    backup: &'static str,
    #[cfg(not(target_os = "macos"))]
    _parents: Vec<File>,
    #[cfg(target_os = "macos")]
    parent: File,
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    home: std::path::PathBuf,
    tool: Tool,
    before: Contents,
    after: BTreeMap<String, [u8; 32]>,
    pending: bool,
}

fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn access(lang: Language) -> String {
    lang.t(
        "无法安全访问 CLI Home，请检查本机目录、链接、权限、占用和文件大小（单份最多 1 MiB）",
        "Cannot safely access CLI Home. Check the local directory, links, permissions, locks and sizes (1 MiB per file).",
    ).into()
}

impl<'a> Home<'a> {
    fn open(dir: &'a Path, tool: Tool, lang: Language) -> Result<Self, String> {
        let (names, backup): (&[&str], _) = match tool {
            Tool::Codex => (&["config.toml", "auth.json"], ".cli-manager-codex.bak"),
            Tool::Claude => (&["settings.json"], ".cli-manager-claude.bak"),
            _ => return Err(access(lang)),
        };
        #[cfg(target_os = "macos")]
        let physical = crate::platform::paths::physical(dir);
        #[cfg(target_os = "macos")]
        let parent = local_fs::lock_cli_directory(physical.as_deref().unwrap_or(dir))
            .ok()
            .and_then(|mut held| held.pop())
            .ok_or_else(|| access(lang))?;
        Ok(Self {
            dir,
            tool,
            lang,
            names,
            backup,
            #[cfg(not(target_os = "macos"))]
            _parents: local_fs::lock_cli_publish_directory(dir).map_err(|_| access(lang))?,
            #[cfg(target_os = "macos")]
            parent,
        })
    }

    fn conflict(&self) -> String {
        self.lang
            .t(
                "CLI Home 已变更，未覆盖外部修改。请刷新并重新预览。",
                "CLI Home changed. External edits were not overwritten. Refresh and preview again.",
            )
            .into()
    }

    fn invalid_backup(&self) -> String {
        self.lang.t(
            "无法验证此 CLI Home 的加密备份，请检查系统凭据及备份文件。",
            "Could not verify the encrypted backup for this CLI Home. Check system credentials and backup.",
        ).into()
    }

    #[cfg(windows)]
    fn lock(&self) -> io::Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        // 不删锁文件，进程退出时独占句柄自动释放，不存在残留锁重建的竞争。
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(0)
            .open(self.dir.join(".cli-manager-global.lock"))?;
        let m = file.metadata()?;
        if !m.is_file()
            || crate::files::is_link(&m)
            || crate::files::text_buffer::identity(&file)?.1
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(file)
    }

    #[cfg(target_os = "macos")]
    fn lock(&self) -> io::Result<()> {
        self.parent.try_lock().map_err(io::Error::from)
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    fn lock(&self) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }

    #[cfg(target_os = "macos")]
    fn directory(&self) -> io::Result<crate::platform::cli_config::Directory> {
        use crate::platform::{cli_config::Directory, safe_fs};
        let dir = Directory::open(self.dir)?;
        if !safe_fs::same(&self.parent, &safe_fs::open(self.dir, true, false)?)? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        Ok(dir)
    }

    fn load(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        let limit = if name == self.backup {
            BACKUP_LIMIT
        } else {
            LIMIT
        };
        #[cfg(target_os = "macos")]
        {
            self.directory()?.read(name.as_ref(), limit)
        }
        #[cfg(not(target_os = "macos"))]
        {
            use std::io::Read;
            let mut options = File::options();
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::{
                    FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
                };
                options
                    .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                    .share_mode(FILE_SHARE_READ);
            }
            let file = match options.read(true).open(self.dir.join(name)) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                other => other?,
            };
            let m = file.metadata()?;
            if !m.is_file()
                || crate::files::is_link(&m)
                || m.len() > limit as u64
                || crate::files::text_buffer::identity(&file)?.1
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            let mut bytes = Vec::new();
            file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
            if bytes.len() > limit {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(Some(bytes))
        }
    }

    fn replace(&self, name: &str, before: Option<&[u8]>, after: Option<&[u8]>) -> io::Result<()> {
        if before == after {
            return Ok(());
        }
        let Some(data) = after else {
            if self.load(name)?.as_deref() != before {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            #[cfg(target_os = "macos")]
            rustix::fs::unlinkat(&self.parent, name, rustix::fs::AtFlags::empty())?;
            #[cfg(not(target_os = "macos"))]
            std::fs::remove_file(self.dir.join(name))?;
            return Ok(());
        };
        #[cfg(target_os = "macos")]
        self.directory()?
            .publish(self.dir, name.as_ref(), before, data)?;
        #[cfg(not(target_os = "macos"))]
        {
            use std::io::Write;
            let mut staged = tempfile::NamedTempFile::new_in(self.dir)?;
            staged.write_all(data)?;
            staged.as_file().sync_all()?;
            let staged = staged.into_temp_path();
            if self.load(name)?.as_deref() != before {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            if before.is_some() {
                staged.persist(self.dir.join(name))?;
            } else {
                staged.persist_noclobber(self.dir.join(name))?;
            }
        }
        Ok(())
    }

    fn contents(&self) -> Result<Contents, String> {
        let mut files = Contents::new();
        for &name in self.names {
            if let Some(bytes) = self.load(name).map_err(|_| access(self.lang))? {
                files.insert(
                    name.into(),
                    String::from_utf8(bytes).map_err(|_| access(self.lang))?,
                );
            }
        }
        Ok(files)
    }

    fn valid(&self, values: &Contents) -> bool {
        values
            .iter()
            .all(|(name, raw)| self.names.contains(&name.as_str()) && raw.len() <= LIMIT)
    }

    fn encode(&self, snapshot: &Snapshot) -> Result<Vec<u8>, String> {
        let json =
            Zeroizing::new(serde_json::to_string(snapshot).map_err(|_| self.invalid_backup())?);
        let bytes = platform::protect(&json).map_err(|_| self.invalid_backup())?;
        if bytes.len() > BACKUP_LIMIT {
            return Err(access(self.lang));
        }
        Ok(bytes)
    }

    fn decode(&self, bytes: &[u8]) -> Result<Snapshot, String> {
        let json = platform::unprotect(bytes).map_err(|_| self.invalid_backup())?;
        let snapshot: Snapshot = serde_json::from_str(&json).map_err(|_| self.invalid_backup())?;
        if snapshot.home != self.dir
            || snapshot.tool != self.tool
            || !self.valid(&snapshot.before)
            || !snapshot
                .after
                .keys()
                .all(|n| self.names.contains(&n.as_str()))
        {
            return Err(self.invalid_backup());
        }
        Ok(snapshot)
    }

    fn recoverable(&self, snapshot: &Snapshot, current: &Contents) -> bool {
        self.names.iter().all(|&name| {
            let value = current.get(name);
            (snapshot.pending && value == snapshot.before.get(name))
                || value.map(|s| digest(s)) == snapshot.after.get(name).copied()
        })
    }

    fn apply(&self, before: &Contents, after: &Contents, restore: bool) -> Result<(), String> {
        if !self.valid(before)
            || !self.valid(after)
            || (!restore && before.keys().any(|key| !after.contains_key(key)))
        {
            return Err(access(self.lang));
        }
        let _lock = self.lock().map_err(|_| access(self.lang))?;
        if self.contents()? != *before {
            return Err(self.conflict());
        }
        if before == after {
            return Ok(());
        }
        let old = self.load(self.backup).map_err(|_| self.invalid_backup())?;
        let previous = old.as_deref().map(|v| self.decode(v)).transpose()?;
        let mut snapshot = if restore {
            let saved = previous.ok_or_else(|| self.invalid_backup())?;
            if saved.before != *after || !self.recoverable(&saved, before) {
                return Err(self.conflict());
            }
            saved
        } else {
            if previous.is_some_and(|s| s.pending && s.before != *before) {
                return Err(self
                    .lang
                    .t(
                        "上次应用中断，请先还原备份。",
                        "The previous operation was interrupted. Restore the backup first.",
                    )
                    .into());
            }
            Snapshot {
                home: self.dir.into(),
                tool: self.tool,
                before: before.clone(),
                after: after.iter().map(|(k, v)| (k.clone(), digest(v))).collect(),
                pending: true,
            }
        };
        snapshot.pending = true;
        let pending = self.encode(&snapshot)?;
        snapshot.pending = false;
        let finished = if restore {
            None
        } else {
            Some(self.encode(&snapshot)?)
        };
        self.replace(self.backup, old.as_deref(), Some(&pending))
            .map_err(|_| self.invalid_backup())?;
        let mut applied = Vec::new();
        let publish = |name: &str, from: &Contents, to: &Contents| {
            self.replace(
                name,
                from.get(name).map(String::as_bytes),
                to.get(name).map(String::as_bytes),
            )
        };
        let result = (|| {
            for &name in self.names {
                if before.get(name) != after.get(name) {
                    publish(name, before, after).map_err(|e| {
                        if e.kind() == io::ErrorKind::AlreadyExists {
                            self.conflict()
                        } else {
                            access(self.lang)
                        }
                    })?;
                    applied.push(name);
                }
            }
            if self.contents()? != *after {
                return Err(self.conflict());
            }
            self.replace(self.backup, Some(&pending), finished.as_deref())
                .map_err(|_| self.invalid_backup())
        })();
        if let Err(error) = result {
            let mut incomplete = false;
            for name in applied.into_iter().rev() {
                incomplete |= publish(name, after, before).is_err();
            }
            if incomplete
                || self
                    .replace(self.backup, Some(&pending), old.as_deref())
                    .is_err()
            {
                return Err(self.lang.t(
                    "未能完整回退，已保留加密备份。请刷新并核对后还原。",
                    "Rollback incomplete. The encrypted backup was retained. Refresh and review before restoring.",
                ).into());
            }
            return Err(error);
        }
        Ok(())
    }
}

pub(crate) fn read(dir: &Path, tool: Tool, lang: Language) -> Result<Contents, String> {
    Home::open(dir, tool, lang)?.contents()
}

pub(crate) fn rollback(
    dir: &Path,
    tool: Tool,
    current: &Contents,
    lang: Language,
) -> Result<Option<Contents>, String> {
    let home = Home::open(dir, tool, lang)?;
    let Some(bytes) = home.load(home.backup).map_err(|_| home.invalid_backup())? else {
        return Ok(None);
    };
    let saved = home.decode(&bytes)?;
    if saved.before == *current {
        return Ok(None);
    }
    if !home.recoverable(&saved, current) {
        return Err(home.conflict());
    }
    Ok(Some(saved.before))
}

pub(crate) fn commit(
    dir: &Path,
    tool: Tool,
    before: &Contents,
    after: &Contents,
    restore: bool,
    lang: Language,
) -> Result<(), String> {
    Home::open(dir, tool, lang)?.apply(before, after, restore)
}

#[cfg(all(test, any(windows, target_os = "macos")))]
mod tests {
    use super::*;
    use std::fs;

    const LANG: Language = Language::English;
    const TOOL: Tool = Tool::Codex;

    fn sample() -> Contents {
        Contents::from([
            ("config.toml".into(), "model = 'example'\n".into()),
            (
                "auth.json".into(),
                r#"{"OPENAI_API_KEY":"not-real"}"#.into(),
            ),
        ])
    }

    #[test]
    fn read_is_side_effect_free_and_rejects_hardlinks_oversize_and_invalid_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert!(read(dir, TOOL, LANG).unwrap().is_empty());
        assert_eq!(fs::read_dir(dir).unwrap().count(), 0);
        assert!(read(dir, Tool::Cmd, LANG).is_err());
        let mut bad = sample();
        bad.insert("../test.txt".into(), "not allowed".into());
        assert!(commit(dir, TOOL, &Contents::new(), &bad, false, LANG).is_err());
        let file = dir.join("auth.json");
        fs::write(&file, "{}").unwrap();
        fs::hard_link(&file, dir.join("linked")).unwrap();
        assert!(read(dir, TOOL, LANG).is_err());
        let large = dir.join("settings.json");
        fs::File::create(large)
            .unwrap()
            .set_len(LIMIT as u64 + 1)
            .unwrap();
        assert!(read(dir, Tool::Claude, LANG).is_err());
    }

    #[cfg_attr(
        target_os = "macos",
        ignore = "requires isolated CLI_MANAGER_TEST_KEYCHAIN"
    )]
    #[test]
    fn encrypted_backup_is_home_bound_and_restore_preserves_absence_and_external_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let initial = "model = 'before'\r\n";
        let target = dir.join("config.toml");
        fs::write(&target, initial).unwrap();
        let before = read(dir, TOOL, LANG).unwrap();
        let next = sample();
        assert!(rollback(dir, TOOL, &before, LANG).unwrap().is_none());
        commit(dir, TOOL, &before, &next, false, LANG).unwrap();
        assert_eq!(read(dir, TOOL, LANG).unwrap(), next);
        assert!(commit(dir, TOOL, &before, &next, false, LANG).is_err());
        let home = Home::open(dir, TOOL, LANG).unwrap();
        let cipher = fs::read(dir.join(home.backup)).unwrap();
        assert!(!String::from_utf8_lossy(&cipher).contains("before"));
        let other = tempfile::tempdir().unwrap();
        fs::write(other.path().join(home.backup), &cipher).unwrap();
        assert!(rollback(other.path(), TOOL, &next, LANG).is_err());
        let restore = rollback(dir, TOOL, &next, LANG).unwrap().unwrap();
        assert_eq!(restore, before);
        fs::write(&target, "external").unwrap();
        let external = read(dir, TOOL, LANG).unwrap();
        assert!(rollback(dir, TOOL, &external, LANG).is_err());
        assert!(commit(dir, TOOL, &next, &restore, true, LANG).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "external");
        fs::write(&target, &next["config.toml"]).unwrap();
        commit(dir, TOOL, &next, &restore, true, LANG).unwrap();
        assert_eq!(read(dir, TOOL, LANG).unwrap(), before);
        assert!(!dir.join("auth.json").exists());
        assert!(rollback(dir, TOOL, &before, LANG).unwrap().is_none());
    }

    #[cfg_attr(
        target_os = "macos",
        ignore = "requires isolated CLI_MANAGER_TEST_KEYCHAIN"
    )]
    #[test]
    fn interrupted_apply_can_only_restore_a_recognized_partial_write() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let after = sample();
        let empty = Contents::new();
        let home = Home::open(dir, TOOL, LANG).unwrap();
        let pending = Snapshot {
            home: dir.into(),
            tool: TOOL,
            before: empty.clone(),
            pending: true,
            after: after.iter().map(|(k, v)| (k.clone(), digest(v))).collect(),
        };
        fs::write(dir.join(home.backup), home.encode(&pending).unwrap()).unwrap();
        drop(home);
        fs::write(dir.join("config.toml"), &after["config.toml"]).unwrap();
        let mixed = read(dir, TOOL, LANG).unwrap();
        assert_eq!(
            rollback(dir, TOOL, &mixed, LANG).unwrap().as_ref(),
            Some(&empty)
        );
        assert!(commit(dir, TOOL, &mixed, &after, false, LANG).is_err());
        commit(dir, TOOL, &mixed, &empty, true, LANG).unwrap();
        assert_eq!(read(dir, TOOL, LANG).unwrap(), empty);
    }

    #[cfg(windows)]
    #[test]
    fn concurrent_commit_and_tampered_backup_never_change_live_files() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let home = Home::open(dir, TOOL, LANG).unwrap();
        let empty = Contents::new();
        let next = sample();
        let held = home.lock().unwrap();
        assert!(commit(dir, TOOL, &empty, &next, false, LANG).is_err());
        assert_eq!(read(dir, TOOL, LANG).unwrap(), empty);
        drop(held);
        commit(dir, TOOL, &empty, &next, false, LANG).unwrap();
        fs::write(dir.join(home.backup), b"invalid").unwrap();
        assert!(rollback(dir, TOOL, &next, LANG).is_err());
        assert!(commit(dir, TOOL, &next, &empty, true, LANG).is_err());
        assert_eq!(read(dir, TOOL, LANG).unwrap(), next);
    }

    #[cfg(windows)]
    #[test]
    fn second_file_failure_restores_first_and_preserves_previous_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let first = sample();
        let empty = Contents::new();
        commit(dir, TOOL, &empty, &first, false, LANG).unwrap();
        let mut next = first.clone();
        next.insert("config.toml".into(), "model='another'".into());
        next.insert("auth.json".into(), "{}".into());
        let _busy = File::options()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(dir.join("auth.json"))
            .unwrap();
        assert!(commit(dir, TOOL, &first, &next, false, LANG).is_err());
        assert_eq!(read(dir, TOOL, LANG).unwrap(), first);
        assert_eq!(rollback(dir, TOOL, &first, LANG).unwrap(), Some(empty));
    }
}
