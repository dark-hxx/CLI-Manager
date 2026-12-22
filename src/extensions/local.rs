use crate::files::is_link;
use serde::{Deserialize, Serialize};
#[cfg(not(target_os = "macos"))]
use std::fs::File;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

pub(super) const MAX_BYTES: usize = 256 * 1024;
pub(super) const MAX_NAME: usize = 128;
pub(super) const MAX_VALUE: usize = 1024;
const MAX_ENTRIES: usize = 128;
const MAX_CHILDREN: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Library {
    pub(super) mcp: Manifest,
    pub(super) skills: Vec<PathBuf>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) order: Vec<String>,
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(super) imported: std::collections::BTreeSet<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) selections: Vec<super::controls::Selection>,
    #[serde(skip_serializing_if = "super::native::State::is_empty")]
    pub(super) native: super::native::State,
    #[serde(skip_serializing_if = "super::records::Records::is_empty")]
    pub(super) records: super::records::Records,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    #[serde(rename = "mcpServers", deserialize_with = "unique_servers")]
    pub servers: BTreeMap<String, Server>,
}

// serde 默认将重复键收敛为最后一项。项目合并不能静默丢失同名定义。
fn unique_servers<'de, D>(reader: D) -> Result<BTreeMap<String, Server>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    struct Servers;
    impl<'de> serde::de::Visitor<'de> for Servers {
        type Value = BTreeMap<String, Server>;

        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("unique MCP server definitions")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut items = BTreeMap::new();
            while let Some((key, server)) = map.next_entry()? {
                if items.insert(key, server).is_some() {
                    return Err(serde::de::Error::custom("duplicate MCP server"));
                }
            }
            Ok(items)
        }
    }
    reader.deserialize_map(Servers)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Server {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Issue {
    Invalid,
    Limit,
    Conflict,
    Missing,
    Exists,
    Io,
}

impl From<std::io::Error> for Issue {
    fn from(_: std::io::Error) -> Self {
        Self::Io
    }
}

impl Library {
    pub(crate) fn local_counts(&self) -> (usize, usize) {
        (self.mcp.servers.len(), self.skills.len())
    }
    pub fn valid(&self) -> bool {
        self.mcp.preview().is_ok()
            && self.native.valid()
            && self.records.valid(&self.skills)
            && self.valid_selections()
            && self.order.iter().enumerate().all(|(i, name)| {
                self.mcp.servers.contains_key(name) && !self.order[..i].contains(name)
            })
            && self
                .imported
                .iter()
                .all(|name| self.mcp.servers.contains_key(name))
            && self.skills.len() <= MAX_ENTRIES
            && self.skills.iter().enumerate().all(|(index, dir)| {
                local_path(dir) && !self.skills[..index].iter().any(|p| same_path(p, dir))
            })
    }

    pub(super) fn add_skills(&mut self, paths: &[PathBuf]) -> Result<usize, Issue> {
        let mut merged = self.skills.clone();
        for dir in paths {
            if !local_path(dir) {
                return Err(Issue::Invalid);
            }
            if !merged.iter().any(|p| same_path(p, dir)) {
                if merged.len() == MAX_ENTRIES {
                    return Err(Issue::Limit);
                }
                merged.push(dir.clone());
            }
        }
        let count = merged.len() - self.skills.len();
        self.skills = merged;
        Ok(count)
    }
}

#[cfg(target_os = "macos")]
pub(super) use crate::platform::paths::same_path;

#[cfg(not(target_os = "macos"))]
pub(super) fn same_path(a: &Path, b: &Path) -> bool {
    a == b || cfg!(windows) && a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}

// 仅用于非敏感的本地清单。严格限定字段，再拒绝常见认证参数、远程 URL 和控制字符。
// 不能从任意位置参数识别所有密钥，因此预览后仍要求用户显式确认。
fn plain(value: &str) -> bool {
    if value.len() > MAX_VALUE || value.chars().any(char::is_control) || value.contains("://") {
        return false;
    }
    let lower = value.to_ascii_lowercase();
    let key_prefix = lower.split([' ', '=', ':', '"', '\'']).any(|part| {
        part.starts_with("sk-") || part.starts_with("ghp_") || part.starts_with("github_pat_")
    });
    !key_prefix
        && ![
            "token",
            "api_key",
            "apikey",
            "api-key",
            "password",
            "passwd",
            "secret",
            "authorization",
            "bearer ",
            "cookie",
            "--key",
            "--auth",
            "--env",
            "--header",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

impl Manifest {
    pub fn preview(&self) -> Result<String, Issue> {
        if self.servers.len() > MAX_ENTRIES {
            return Err(Issue::Limit);
        }
        let mut budget = MAX_BYTES;
        for (name, server) in &self.servers {
            if name.trim().is_empty()
                || name.trim() != name
                || name.len() > MAX_NAME
                || !plain(name)
                || server.command.trim().is_empty()
                || !plain(&server.command)
                || server.args.len() > 64
                || !server.args.iter().all(|s| plain(s))
            {
                return Err(Issue::Invalid);
            }
            let size = name.len()
                + server.command.len()
                + server.args.iter().map(String::len).sum::<usize>();
            budget = budget.checked_sub(size).ok_or(Issue::Limit)?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|_| Issue::Invalid)?;
        if text.len() > MAX_BYTES {
            return Err(Issue::Limit);
        }
        Ok(text)
    }

    pub fn read(path: &Path) -> Result<Self, Issue> {
        if !json_path(path) || !plain_path(path)?.is_file() {
            return Err(Issue::Invalid);
        }
        let mut bytes = Vec::new();
        #[cfg(target_os = "macos")]
        let file = crate::platform::extensions::open(path, false, false)?;
        #[cfg(not(target_os = "macos"))]
        let file = File::open(path)?;
        file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > MAX_BYTES {
            return Err(Issue::Limit);
        }
        let input = Self::from_json(&bytes)?;
        if input.servers.is_empty() {
            return Err(Issue::Invalid);
        }
        Ok(input)
    }

    // serde 结构体也接受位置数组；本地导入、编辑和项目投放统一要求具名对象。
    pub(super) fn from_json(bytes: &[u8]) -> Result<Self, Issue> {
        if bytes.len() > MAX_BYTES {
            return Err(Issue::Limit);
        }
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        let input: Self = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
        let shape: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| Issue::Invalid)?;
        if !shape
            .get("mcpServers")
            .and_then(serde_json::Value::as_object)
            .is_some_and(|servers| servers.values().all(serde_json::Value::is_object))
        {
            return Err(Issue::Invalid);
        }
        input.preview()?;
        Ok(input)
    }

    pub fn merge(&mut self, incoming: Self) -> Result<(), Issue> {
        if incoming
            .servers
            .keys()
            .any(|name| self.servers.contains_key(name))
        {
            return Err(Issue::Conflict);
        }
        let mut merged = self.clone();
        merged.servers.extend(incoming.servers);
        merged.preview()?;
        *self = merged;
        Ok(())
    }

    pub fn edited(
        &self,
        original: Option<&(String, Server)>,
        name: &str,
        server: Server,
    ) -> Result<(Self, String), Issue> {
        let mut candidate = self.clone();
        if let Some((old_name, old_server)) = original
            && candidate.servers.remove(old_name).as_ref() != Some(old_server)
        {
            return Err(Issue::Conflict);
        }
        if candidate.servers.insert(name.to_owned(), server).is_some() {
            return Err(Issue::Conflict);
        }
        let preview = candidate.preview()?;
        Ok((candidate, preview))
    }

    pub fn export(&self, path: &Path) -> Result<(), Issue> {
        if !json_path(path)
            || !local_path(path)
            || !plain_path(path.parent().ok_or(Issue::Invalid)?)?.is_dir()
        {
            return Err(Issue::Invalid);
        }
        let data = self.preview()?;
        #[cfg(target_os = "macos")]
        let opened = crate::platform::extensions::create_file(path);
        #[cfg(not(target_os = "macos"))]
        let opened = File::create_new(path);
        let mut file = opened.map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Issue::Exists
            } else {
                Issue::Io
            }
        })?;
        file.write_all(data.as_bytes())?;
        file.sync_all()?;
        Ok(())
    }
}

fn json_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
}

pub(crate) fn local_path(path: &Path) -> bool {
    path.is_absolute()
        && path.to_str().is_some_and(|s| s.len() <= 4096)
        && path.components().all(|part| match part {
            Component::Prefix(prefix) => matches!(prefix.kind(), std::path::Prefix::Disk(_)),
            Component::RootDir => true,
            Component::Normal(name) => name.to_str().is_some_and(|s| {
                (cfg!(target_os = "macos") || (!s.contains(':') && !s.ends_with(['.', ' '])))
                    && !s.chars().any(char::is_control)
            }),
            _ => false,
        })
}

// 从卷根逐层检查，包含用户所选目录及其父目录，不能经由符号链接或 Junction 扩大检查范围。
pub(super) fn plain_path(path: &Path) -> Result<fs::Metadata, Issue> {
    if !local_path(path) {
        return Err(Issue::Invalid);
    }
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    let mut current = PathBuf::new();
    for component in path.components() {
        current.push(component);
        if matches!(component, Component::Normal(_))
            && current != path
            && is_link(&fs::symlink_metadata(&current)?)
        {
            return Err(Issue::Invalid);
        }
    }
    let meta = fs::symlink_metadata(path)?;
    if is_link(&meta) {
        return Err(Issue::Invalid);
    }
    Ok(meta)
}

pub(super) fn skill(dir: &Path) -> bool {
    super::local_drive_metadata(dir).is_some_and(|m| m.is_dir())
        && fs::symlink_metadata(dir.join("SKILL.md")).is_ok_and(|m| !is_link(&m) && m.is_file())
}

// 详情必须显式打开。固定目录链，按普通文件句柄限量读取，拒绝重解析点和硬链接。
pub(super) fn skill_detail(dir: &Path) -> Result<String, Issue> {
    let _held = super::deploy::lock_root(dir, false).map_err(|_| Issue::Invalid)?;
    let bytes = super::deploy::read_file(&dir.join("SKILL.md"), MAX_BYTES).map_err(|error| {
        if error == super::deploy::Issue::Limit {
            Issue::Limit
        } else {
            Issue::Missing
        }
    })?;
    let text = std::str::from_utf8(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .map_err(|_| Issue::Missing)?;
    if text.trim().is_empty() || text.contains('\0') {
        return Err(Issue::Missing);
    }
    Ok(text
        .chars()
        .filter(|&c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect())
}

// 只查找用户所选集合目录的直接子目录；不读取 SKILL.md 正文，不递归、不自动探测家目录。
pub(super) fn discover(root: &Path) -> Result<Vec<PathBuf>, Issue> {
    if !super::local_drive_metadata(root).is_some_and(|m| m.is_dir()) {
        return Err(Issue::Invalid);
    }
    let mut found = Vec::new();
    for (index, entry) in fs::read_dir(root)?.enumerate() {
        if index >= MAX_CHILDREN {
            return Err(Issue::Limit);
        }
        let entry = entry?;
        if entry.file_type()?.is_dir() && skill(&entry.path()) {
            if found.len() == MAX_ENTRIES {
                return Err(Issue::Limit);
            }
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_preview_and_export_are_limited_to_local_definitions() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let source = dir.path().join("source.json");
        let copy = dir.path().join("CLI-Manager-MCP.json");
        let raw = r#"{"mcpServers":{"task-manager":{"command":"node","args":["local demo.js"]}}}"#;
        fs::write(&source, raw)?;
        let mut library = Library::default();
        let incoming = Manifest::read(&source).unwrap();
        assert!(library.mcp.servers.is_empty());
        library.mcp.merge(incoming).unwrap();
        let before = library.mcp.preview().unwrap();
        assert_eq!(
            library.mcp.merge(Manifest::read(&source).unwrap()),
            Err(Issue::Conflict)
        );
        assert_eq!(library.mcp.preview().unwrap(), before);
        assert!(library.valid());
        library.mcp.export(&copy).unwrap();
        assert_eq!(library.mcp.export(&source), Err(Issue::Exists));
        assert_eq!(fs::read_to_string(&source)?, raw);
        assert_eq!(Manifest::read(&copy).unwrap().preview().unwrap(), before);
        Ok(())
    }

    #[test]
    fn reject_unsupported_fields_sensitive_flags_and_oversized_inputs() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("case.json");
        for json in [
            r#"{"mcpServers":{"demo":{"command":"app","env":{}}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","headers":{}}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","args":["--api-key"]}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","args":["--token"]}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","args":["a\nb"]}}}"#,
            r#"{"mcpServers":{"demo":{"command":"app","args":["https://example.invalid"]}}}"#,
            r#"{"mcpServers":{"demo":{"command":" "}}}"#,
            r#"{"mcpServers":{},"other":{}}"#,
            "bad json",
        ] {
            fs::write(&file, json)?;
            assert!(matches!(Manifest::read(&file), Err(Issue::Invalid)));
        }
        fs::write(&file, vec![b' '; MAX_BYTES + 1])?;
        assert!(matches!(Manifest::read(&file), Err(Issue::Limit)));
        Ok(())
    }

    #[test]
    fn skills_are_shallow_references_not_copied_or_deleted() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let direct = dir.path().join("中文 skill");
        let nested = dir.path().join("other").join("nested");
        fs::create_dir_all(&nested)?;
        fs::create_dir(&direct)?;
        let marker = direct.join("SKILL.md");
        fs::write(&marker, [0xff, 0x00, 0x80])?;
        fs::write(nested.join("SKILL.md"), b"nested")?;
        assert!(skill(&direct));
        assert!(!skill(dir.path()));
        let found = discover(dir.path()).unwrap();
        assert_eq!(found.as_slice(), std::slice::from_ref(&direct));
        let mut library = Library::default();
        assert_eq!(library.add_skills(&found), Ok(1));
        assert_eq!(library.add_skills(&found), Ok(0));
        assert!(library.add_skills(&[PathBuf::from("../relative")]).is_err());
        assert_eq!(library.skills, found);
        let decoded: Library = serde_json::from_slice(&serde_json::to_vec(&library)?)?;
        assert!(decoded.valid());
        assert_eq!(decoded.skills, found);
        library.skills.clear();
        assert_eq!(fs::read(&marker)?, [0xff, 0x00, 0x80]);
        fs::rename(&marker, direct.join("moved.md"))?;
        assert!(!skill(&direct));
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn detail_accepts_bounded_utf8_and_rejects_invalid_or_linked_files() -> anyhow::Result<()> {
        let root = tempfile::tempdir()?;
        let source = root.path().join("example");
        fs::create_dir(&source)?;
        let marker = source.join("SKILL.md");
        fs::write(&marker, "\u{feff}# 用法\r\nOnly text")?;
        assert_eq!(skill_detail(&source).unwrap(), "# 用法\nOnly text");
        fs::write(&marker, [0xff, 0x00])?;
        assert!(skill_detail(&source).is_err());
        fs::write(&marker, vec![b'x'; MAX_BYTES + 1])?;
        assert_eq!(skill_detail(&source), Err(Issue::Limit));
        fs::write(&marker, "source")?;
        fs::hard_link(&marker, root.path().join("linked"))?;
        assert!(skill_detail(&source).is_err());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn local_paths_exclude_unc_devices_and_data_streams() {
        for path in [
            r"\\example.invalid\skills",
            r"\\?\C:\dir",
            r"C:\dir\file:stream",
            r"C:\a\..\b",
        ] {
            assert!(!local_path(Path::new(path)));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_local_path_allows_system_alias_but_not_user_links() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir_in("/tmp")?;
        let folder = tmp.path().join("项目: folder.");
        fs::create_dir(&folder)?;
        let file = folder.join("history.jsonl");
        fs::write(&file, b"{}")?;
        assert!(plain_path(&file).is_ok_and(|m| m.is_file()));
        let link = tmp.path().join("alias");
        std::os::unix::fs::symlink(&folder, &link)?;
        assert!(plain_path(&link.join("history.jsonl")).is_err());
        assert!(!local_path(&folder.join("../other")));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_folders_and_manifests_are_not_followed() -> anyhow::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir()?;
        let target = dir.path().join("original");
        let linked = dir.path().join("linked");
        fs::create_dir(&target)?;
        fs::write(target.join("SKILL.md"), b"test")?;
        symlink(&target, &linked)?;
        assert!(!skill(&linked));
        assert!(discover(&linked).is_err());
        assert_eq!(discover(dir.path()).unwrap(), [target]);
        Ok(())
    }
}
