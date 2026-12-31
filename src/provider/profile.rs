//! Codex 把审核决定保存在 --profile 指向的文件里。只继承本地同一身份的决定，
//! 不扫描随机旧文件，不向全局配置写入，也不在启动时计算或补发信任哈希。
use crate::{local_fs, model::Language};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
#[cfg(not(target_os = "macos"))]
use std::io::Write;
use std::{path::Path, sync::Mutex};
use toml::{Table, Value};

// 同一进程可能同时恢复多个标签。锁只覆盖文件更新，不持有到 CLI 退出。
static WRITER: Mutex<()> = Mutex::new(());

fn identity<'a>(doc: &'a Table, id: &str) -> Option<(&'a str, &'a str)> {
    if doc.get("model_provider")?.as_str()? != id {
        return None;
    }
    let provider = doc.get("model_providers")?.get(id)?;
    Some((
        provider.get("base_url")?.as_str()?,
        provider.get("env_key")?.as_str()?,
    ))
}

fn table<'a>(parent: &'a mut Table, key: &str) -> Option<&'a mut Table> {
    parent
        .entry(key)
        .or_insert_with(|| Value::Table(Table::new()))
        .as_table_mut()
}

fn retain_decisions(next: &mut Table, old: &Table) -> Option<()> {
    // 供应商源内容即便包含 state / trust_level 也不代表用户在此 Home 做过选择。
    if let Some(hooks) = next.get_mut("hooks") {
        hooks.as_table_mut()?.remove("state");
    }
    if let Some(projects) = next.get_mut("projects") {
        for (_, project) in projects.as_table_mut()? {
            project.as_table_mut()?.remove("trust_level");
        }
    }
    if let Some(hooks) = old.get("hooks")
        && let Some(state) = hooks.as_table()?.get("state")
    {
        for entry in state.as_table()?.values() {
            let entry = entry.as_table()?;
            if entry.get("enabled").is_some_and(|v| !v.is_bool())
                || entry.get("trusted_hash").is_some_and(|v| !v.is_str())
            {
                return None;
            }
        }
        table(next, "hooks")?.insert("state".into(), state.clone());
    }
    if let Some(projects) = old.get("projects") {
        for (dir, project) in projects.as_table()? {
            let Some(level) = project.as_table()?.get("trust_level") else {
                continue;
            };
            if !matches!(level.as_str(), Some("trusted" | "untrusted")) {
                return None;
            }
            table(table(next, "projects")?, dir)?.insert("trust_level".into(), level.clone());
        }
    }
    Some(())
}

// 两条发布路径共用的内容：名称、身份与合并规则和写入位置无关。
struct Draft<'a> {
    next: Table,
    id: &'a str,
    name: String,
    legacy_file: String,
    legacy_key: String,
    lang: Language,
}

impl<'a> Draft<'a> {
    fn new(provider: u64, id: &'a str, body: &str, lang: Language) -> Result<Self> {
        let next: Table = toml::from_str(body).ok().context(invalid(lang))?;
        let (endpoint, key_var) = identity(&next, id).context(invalid(lang))?;
        // 工作区 ID 是局部序号。区分工作区、供应商和实际路由，避免并发续聊串用端点。
        // 名称不含密钥、模型和项目目录，改模型、换密钥或切换项目不丢失审核决定。
        let root = crate::model::data_dir()?;
        let fingerprint = |key: &str| {
            let mut digest = Sha256::new();
            digest.update(root.as_os_str().as_encoded_bytes());
            digest.update(provider.to_le_bytes());
            for part in [id, endpoint, key] {
                digest.update([0]);
                digest.update(part.as_bytes());
            }
            format!("{:x}", digest.finalize())
        };
        let legacy_key = if key_var == format!("CLI_MANAGER_PROVIDER_{provider:016X}_API_KEY") {
            format!("FARDOCK_PROVIDER_{provider:016X}_API_KEY")
        } else {
            key_var.to_owned()
        };
        Ok(Self {
            name: format!("cli-manager-p-{:.40}", fingerprint(key_var)),
            legacy_file: format!("fardock-p-{:.40}.config.toml", fingerprint(&legacy_key)),
            legacy_key,
            next,
            id,
            lang,
        })
    }

    /// 返回待写入的内容；与现有文件等价时为 None。
    fn merge(
        &mut self,
        before: Option<&[u8]>,
        read_legacy: impl FnOnce(&str) -> Result<Option<Vec<u8>>>,
    ) -> Result<Option<Vec<u8>>> {
        let invalid = invalid(self.lang);
        let old = match before {
            // Never scan for old decisions or consult an older file when a new one exists.
            None => match read_legacy(&self.legacy_file)? {
                None => Table::new(),
                Some(bytes) => {
                    let mut doc: Table = toml::from_slice(&bytes).ok().context(invalid)?;
                    let (url, _) = identity(&self.next, self.id).context(invalid)?;
                    ensure!(
                        identity(&doc, self.id) == Some((url, self.legacy_key.as_str())),
                        invalid
                    );
                    // A changed hook command must be reviewed again. Never mint a trust hash.
                    let hooks = |table: &Table| {
                        let mut hooks = table
                            .get("hooks")
                            .and_then(Value::as_table)
                            .cloned()
                            .unwrap_or_default();
                        hooks.remove("state");
                        hooks
                    };
                    if hooks(&doc) != hooks(&self.next) {
                        doc.remove("hooks");
                    }
                    doc
                }
            },
            Some(bytes) => {
                let doc: Table = toml::from_slice(bytes).ok().context(invalid)?;
                ensure!(
                    identity(&doc, self.id) == identity(&self.next, self.id),
                    invalid
                );
                doc
            }
        };
        retain_decisions(&mut self.next, &old).context(invalid)?;
        if before.is_some() && old == self.next {
            return Ok(None);
        }
        let bytes = toml::to_string_pretty(&self.next).ok().context(invalid)?;
        ensure!(
            bytes.len() <= local_fs::CODEX_PROFILE_LIMIT,
            access(self.lang)
        );
        Ok(Some(bytes.into_bytes()))
    }
}

fn invalid(lang: Language) -> &'static str {
    lang.t(
        "Codex 专属配置或本地信任记录格式异常，未覆盖原件",
        "Invalid Codex provider profile or trust state. Original left intact.",
    )
}

fn access(lang: Language) -> &'static str {
    lang.t(
        "无法安全读写 Codex 专属配置，请检查权限、占用、链接及文件大小（最多 4 MiB）",
        "Cannot safely access Codex profile. Check permissions, locks, links and size (4 MiB max).",
    )
}

fn changed(lang: Language) -> &'static str {
    lang.t(
        "Codex 专属配置已被其他进程更新，请重新启动此终端",
        "Codex profile changed concurrently. Retry launching the terminal.",
    )
}

/// `dir` 是发行版内的 Linux 路径，读写都在发行版内完成。
pub(super) fn publish_wsl(
    place: &crate::wsl::Place,
    dir: &str,
    provider: u64,
    id: &str,
    body: &str,
    lang: Language,
) -> Result<String> {
    let mut draft = Draft::new(provider, id, body, lang)?;
    let path = format!("{dir}/{}.config.toml", draft.name);
    let _writer = WRITER.lock().map_err(|_| anyhow::anyhow!(access(lang)))?;
    let before = place
        .read(&path, local_fs::CODEX_PROFILE_LIMIT)
        .context(access(lang))?;
    if let Some(bytes) = draft.merge(before.as_deref(), |file| {
        place
            .read(&format!("{dir}/{file}"), local_fs::CODEX_PROFILE_LIMIT)
            .context(access(lang))
    })? {
        place
            .replace(&path, before.as_deref(), &bytes)
            .map_err(|e| {
                anyhow::anyhow!(if e.kind() == std::io::ErrorKind::AlreadyExists {
                    changed(lang)
                } else {
                    access(lang)
                })
            })?;
    }
    Ok(draft.name)
}

pub(super) fn publish(
    dir: &Path,
    provider: u64,
    id: &str,
    body: &str,
    lang: Language,
) -> Result<String> {
    let access = access(lang);
    let changed = changed(lang);
    let mut draft = Draft::new(provider, id, body, lang)?;
    let name = draft.name.clone();
    let path = dir.join(format!("{name}.config.toml"));
    let _writer = WRITER.lock().map_err(|_| anyhow::anyhow!(access))?;
    #[cfg(not(target_os = "macos"))]
    let _guards = local_fs::lock_cli_publish_directory(dir).map_err(|_| anyhow::anyhow!(access))?;
    #[cfg(not(target_os = "macos"))]
    let read = || local_fs::inspect_cli_config(&path).map_err(|_| anyhow::anyhow!(access));
    #[cfg(target_os = "macos")]
    let parent = crate::platform::cli_config::Directory::open(dir).context(access)?;
    #[cfg(target_os = "macos")]
    let file = path.file_name().context(access)?;
    #[cfg(target_os = "macos")]
    let read = || {
        parent
            .read(file, local_fs::CODEX_PROFILE_LIMIT)
            .context(access)
    };
    let before = read()?;
    let Some(bytes) = draft.merge(before.as_deref(), |legacy| {
        #[cfg(not(target_os = "macos"))]
        return local_fs::inspect_cli_config(&dir.join(legacy))
            .map_err(|_| anyhow::anyhow!(access));
        #[cfg(target_os = "macos")]
        parent
            .read(std::ffi::OsStr::new(legacy), local_fs::CODEX_PROFILE_LIMIT)
            .context(access)
    })?
    else {
        return Ok(name);
    };
    #[cfg(target_os = "macos")]
    parent
        .publish(dir, file, before.as_deref(), &bytes)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                anyhow::anyhow!(changed)
            } else {
                anyhow::anyhow!(access)
            }
        })?;
    #[cfg(not(target_os = "macos"))]
    {
        let mut staged = tempfile::NamedTempFile::new_in(dir).context(access)?;
        staged.write_all(&bytes).context(access)?;
        staged.as_file().sync_all().context(access)?;
        let staged = staged.into_temp_path();
        ensure!(read()? == before, changed);
        if before.is_some() {
            staged.persist(&path).context(access)?;
        } else {
            staged.persist_noclobber(&path).context(access)?;
        }
    }
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const GENERATED: &str = r#"
model_provider = 'team'
model = 'original'
[model_providers.team]
base_url = 'http://127.0.0.1:9/v1'
env_key = 'TEST_KEY'
[hooks.state.foreign]
trusted_hash = 'not-local'
[projects.repo]
trust_level = 'trusted'
custom = 1
"#;

    #[test]
    fn legacy_decisions_are_scoped_and_current_profile_wins() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let body = GENERATED.replace("TEST_KEY", "CLI_MANAGER_PROVIDER_0000000000000007_API_KEY");
        let draft = Draft::new(7, "team", &body, Language::English)?;
        let old = dir.join(&draft.legacy_file);
        let saved = GENERATED
            .replace("TEST_KEY", "FARDOCK_PROVIDER_0000000000000007_API_KEY")
            .replace("not-local", "old-local");
        let write = |text: &str| publish(dir, 7, "team", text, Language::English);
        fs::write(&old, saved.replace(":9/", ":8/"))?;
        assert!(write(&body).is_err());
        fs::write(&old, &saved)?;
        let path = dir.join(format!("{}.config.toml", write(&body)?));
        let fresh = fs::read_to_string(&path)?;
        assert!(fresh.contains("old-local") && fresh.contains("CLI_MANAGER_PROVIDER_"));
        assert!(!fresh.contains("not-local") && !fresh.contains("FARDOCK_PROVIDER_"));
        assert_eq!(fs::read_to_string(&old)?, saved);
        fs::write(&path, fresh.replace("old-local", "current"))?;
        write(&body)?;
        assert!(fs::read_to_string(&path)?.contains("current"));
        fs::remove_file(&path)?;
        write(&format!("{body}\n[hooks.changed]\ncommand='different'"))?;
        assert!(!fs::read_to_string(&path)?.contains("old-local"));
        Ok(())
    }

    #[test]
    fn only_native_decisions_survive_profile_refresh() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let base = "[hooks.state.global]\ntrusted_hash='global'";
        fs::write(dir.join("config.toml"), base)?;
        let write = |provider, body: &str| publish(dir, provider, "team", body, Language::English);
        let name = write(7, GENERATED)?;
        let path = dir.join(format!("{name}.config.toml"));
        let fresh = fs::read_to_string(&path)?;
        assert!(!fresh.contains("trusted_hash") && !fresh.contains("trust_level"));
        let mut saved: Table = toml::from_str(&fresh)?;
        saved["projects"]["repo"]
            .as_table_mut()
            .unwrap()
            .insert("trust_level".into(), "untrusted".into());
        let mut text = toml::to_string(&saved)?;
        text.push_str(
            "\n[projects.other]\ntrust_level='trusted'\nobsolete=true\n\
             [hooks.state.confirmed]\ntrusted_hash='saved'\n\
             [hooks.state.disabled]\nenabled=false\ntrusted_hash='old'\n",
        );
        fs::write(&path, text)?;
        let changed = GENERATED
            .replace("original", "new")
            .replace("custom = 1", "custom = 2");
        assert_eq!(write(7, &changed)?, name);
        let result: Table = toml::from_slice(&fs::read(&path)?)?;
        assert_eq!(result["model"].as_str(), Some("new"));
        let hooks = &result["hooks"]["state"];
        assert_eq!(hooks["confirmed"]["trusted_hash"].as_str(), Some("saved"));
        assert_eq!(hooks["disabled"]["enabled"].as_bool(), Some(false));
        assert_eq!(hooks["disabled"]["trusted_hash"].as_str(), Some("old"));
        assert_eq!(hooks.as_table().unwrap().len(), 2);
        let projects = &result["projects"];
        assert_eq!(projects["repo"]["trust_level"].as_str(), Some("untrusted"));
        assert_eq!(projects["repo"]["custom"].as_integer(), Some(2));
        assert_eq!(projects["other"]["trust_level"].as_str(), Some("trusted"));
        assert!(projects["other"].get("obsolete").is_none());
        assert_eq!(fs::read_to_string(dir.join("config.toml"))?, base);
        for separate in [
            write(8, GENERATED)?,
            write(7, &GENERATED.replace(":9/", ":8/"))?,
            publish(
                dir,
                7,
                "resume",
                &GENERATED.replace("team", "resume"),
                Language::English,
            )?,
        ] {
            assert_ne!(name, separate);
            let data = fs::read_to_string(dir.join(format!("{separate}.config.toml")))?;
            assert!(!data.contains("trusted_hash") && !data.contains("trust_level"));
        }
        // 移除决定后不能从早期副本恢复它。
        fs::write(&path, fresh)?;
        write(7, &changed)?;
        assert!(!fs::read_to_string(&path)?.contains("trusted_hash"));
        Ok(())
    }

    #[test]
    fn concurrent_large_profile_reuse_and_unsafe_files() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let dir = temp.path();
        let body = format!("description='{}'\n{GENERATED}", "a".repeat(300 * 1024));
        let create = || publish(dir, 1, "team", &body, Language::English);
        let (left, right) = std::thread::scope(|s| {
            let worker = s.spawn(create);
            (create(), worker.join().unwrap())
        });
        let name = left?;
        assert_eq!(name, right?);
        assert_eq!(fs::read_dir(dir)?.count(), 1);
        let path = dir.join(format!("{name}.config.toml"));
        let valid = fs::read_to_string(&path)?;
        let link = dir.join("another-file");
        fs::hard_link(&path, &link)?;
        assert!(create().is_err());
        assert_eq!(fs::read_to_string(&link)?, valid);
        fs::remove_file(link)?;
        for invalid in [
            "invalid [".to_owned(),
            "model_provider='unrelated'".to_owned(),
            format!("{valid}\n[projects.other]\ntrust_level='maybe'"),
            format!("{valid}\n[hooks.state.bad]\nenabled='no'"),
        ] {
            fs::write(&path, &invalid)?;
            assert!(create().is_err());
            assert_eq!(fs::read_to_string(&path)?, invalid);
        }
        Ok(())
    }
}
