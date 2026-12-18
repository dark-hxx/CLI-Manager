//! 只追加经过选择且磁盘缺少的定义。已有项目参数不进入视图、通知或日志。
use super::{
    deploy::{Issue, Source, Status, exclusive},
    local::{MAX_BYTES, Manifest},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};
use zeroize::Zeroizing;

impl Source {
    pub(super) fn selected(mcp: &Manifest, names: &BTreeSet<String>) -> Result<Self, Issue> {
        let mut subset = Manifest::default();
        for name in names {
            let server = mcp.servers.get(name).ok_or(Issue::Changed)?;
            subset.servers.insert(name.clone(), server.clone());
        }
        Self::manifest(&subset)
    }
}

pub(super) struct Plan {
    pub rows: BTreeMap<String, Status>,
    pub backup: Option<PathBuf>,
    before: Option<Zeroizing<Vec<u8>>>,
    after: Zeroizing<Vec<u8>>,
}

fn parse(input: &[u8]) -> Result<Manifest, Issue> {
    Manifest::from_json(input).map_err(|error| match error {
        super::local::Issue::Limit => Issue::Limit,
        _ => Issue::Format,
    })
}

impl Plan {
    pub fn inspect(
        root: &Path,
        selected: &Manifest,
        current: Option<Vec<u8>>,
    ) -> Result<Self, Issue> {
        let before = current.map(Zeroizing::new);
        let mut existing = match &before {
            Some(bytes) => parse(bytes)?,
            None => Manifest::default(),
        };
        let mut additions = Manifest::default();
        let mut rows = BTreeMap::new();
        for (name, server) in &selected.servers {
            let status = match existing.servers.get(name) {
                Some(other) if other == server => Status::Matches,
                Some(_) => Status::Differs,
                None => {
                    additions.servers.insert(name.clone(), server.clone());
                    Status::Missing
                }
            };
            rows.insert(name.clone(), status);
        }
        let mut plan = Self {
            rows,
            backup: None,
            before,
            after: Zeroizing::default(),
        };
        if plan.status() != Status::Missing {
            return Ok(plan);
        }
        if let Some(original) = &plan.before {
            // 顶层严格限定为单个 mcpServers 对象，最后两个右括号必定分别关闭这两个对象。
            // 插入前后均验证具体语义，保留原有条目的字节、顺序、可选字段和 BOM。
            let end = original
                .iter()
                .rposition(|&b| b == b'}')
                .ok_or(Issue::Format)?;
            let at = original[..end]
                .iter()
                .rposition(|&b| b == b'}')
                .ok_or(Issue::Format)?;
            let added = serde_json::to_vec(&additions.servers).map_err(|_| Issue::Format)?;
            plan.after.extend_from_slice(&original[..at]);
            if !existing.servers.is_empty() {
                plan.after.push(b',');
            }
            plan.after.extend_from_slice(&added[1..added.len() - 1]);
            plan.after.extend_from_slice(&original[at..]);
            existing.servers.extend(additions.servers);
            if parse(&plan.after)?.servers != existing.servers {
                return Err(Issue::Format);
            }
            let time = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_err(|_| Issue::Io)?;
            plan.backup = Some(root.join(format!(".mcp.json.fardock-{}.bak", time.as_nanos())));
        } else {
            plan.after =
                Zeroizing::new(selected.preview().map_err(|_| Issue::Format)?.into_bytes());
        }
        Ok(plan)
    }

    pub fn status(&self) -> Status {
        if self.rows.values().any(|item| *item == Status::Differs) {
            Status::Differs
        } else if self.rows.values().any(|item| *item == Status::Missing) {
            Status::Missing
        } else {
            Status::Matches
        }
    }

    pub fn same_input(&self, other: &Self) -> bool {
        self.before == other.before && self.after == other.after
    }

    pub fn verified(&self, checked: &Self) -> bool {
        checked.before.as_ref() == Some(&self.after)
    }

    pub fn append(
        &self,
        path: &Path,
        #[cfg(target_os = "macos")] parent: &File,
    ) -> Result<(), Issue> {
        let original = self.before.as_ref().ok_or(Issue::Changed)?;
        let backup = self.backup.as_ref().ok_or(Issue::Changed)?;
        replace_with_backup(
            path,
            original,
            &self.after,
            backup,
            #[cfg(target_os = "macos")]
            parent,
        )
    }
}

pub(super) fn replace_with_backup(
    path: &Path,
    original: &[u8],
    after: &[u8],
    backup: &Path,
    #[cfg(target_os = "macos")] parent: &File,
) -> Result<(), Issue> {
    if original.len().max(after.len()) > MAX_BYTES {
        return Err(Issue::Limit);
    }
    let mut target = exclusive(path)?;
    if !same_bytes(&mut target, original)? {
        return Err(Issue::Changed);
    }
    // 独占目标句柄，从最终比对到回读都不按路径重新打开；备份只新建，绝不覆盖。
    #[cfg(not(target_os = "macos"))]
    let mut copy = {
        let mut options = File::options();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0);
        }
        options
            .create_new(true)
            .read(true)
            .write(true)
            .open(backup)?
    };
    #[cfg(target_os = "macos")]
    let mut copy = {
        if path.parent() != backup.parent() || path == backup {
            return Err(Issue::Unsafe);
        }
        crate::platform::extensions::create_file_at(
            parent,
            backup.file_name().ok_or(Issue::Unsafe)?,
        )?
    };
    write_verify(&mut copy, original)?;
    // flock is advisory. Reject external edits and parent/file replacement
    // during backup; write and verify through the already checked descriptor.
    #[cfg(target_os = "macos")]
    {
        use crate::platform::extensions as mac;
        if !mac::same(
            parent,
            &mac::open(path.parent().ok_or(Issue::Unsafe)?, true, false)?,
        )? || !mac::same(&target, &mac::open(path, false, false)?)?
            || !mac::same(&copy, &mac::open(backup, false, false)?)?
            || !same_bytes(&mut target, original)?
        {
            return Err(Issue::Changed);
        }
    }
    if write_verify(&mut target, after).is_err() {
        // I/O 中断时尝试通过同一句柄恢复；保留备份供人工核查。
        let _ = write_verify(&mut target, original);
        return Err(Issue::Incomplete);
    }
    #[cfg(target_os = "macos")]
    if !crate::platform::extensions::same(
        &target,
        &crate::platform::extensions::open(path, false, false)?,
    )? {
        return Err(Issue::Incomplete);
    }
    Ok(())
}

fn same_bytes(file: &mut File, expected: &[u8]) -> Result<bool, Issue> {
    file.rewind()?;
    let mut actual = Zeroizing::new(Vec::new());
    file.take(MAX_BYTES as u64 + 1).read_to_end(&mut actual)?;
    Ok(actual.as_slice() == expected)
}

fn write_verify(file: &mut File, bytes: &[u8]) -> Result<(), Issue> {
    file.rewind()?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    file.sync_all()?;
    if !same_bytes(file, bytes)? {
        return Err(Issue::Io);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local() -> Manifest {
        serde_json::from_str(
            r#"{"mcpServers":{
            "one":{"command":"demo"},
            "two":{"command":"second","args":["x } y"]},
            "not-selected":{"command":"unused"}
        }}"#,
        )
        .unwrap()
    }

    #[test]
    fn selection_is_explicit_and_detects_changed_or_missing_sources() {
        let mut current = local();
        assert!(Source::selected(&current, &BTreeSet::new()).is_err());
        let selected = BTreeSet::from(["one".into()]);
        let before = Source::selected(&current, &selected).unwrap();
        let Source::Mcp(json) = &before else {
            panic!("expected MCP")
        };
        assert_eq!(
            serde_json::from_str::<Manifest>(json)
                .unwrap()
                .servers
                .len(),
            1
        );
        current.servers.get_mut("one").unwrap().command = "changed".into();
        assert!(Source::selected(&current, &selected).unwrap() != before);
        current.servers.remove("one");
        assert!(matches!(
            Source::selected(&current, &selected),
            Err(Issue::Changed)
        ));
    }

    #[test]
    fn invalid_sensitive_duplicate_and_oversized_configurations_are_rejected() {
        let root = Path::new("fixture");
        for raw in [
            r#"{"mcpServers":{"a":{"command":"one"},"a":{"command":"two"}}}"#,
            r#"{"mcpServers":{"a":{"command":"demo","command":"other"}}}"#,
            r#"{"mcpServers":{"a":{"command":"demo","args":["--token"]}}}"#,
            r#"{"mcpServers":{"a":{"command":"demo","env":{"A":"test"}}}}"#,
            r#"{"mcpServers":{},"other":true}"#,
            r#"{"mcpServers":{},"mcpServers":{}}"#,
            r#"{"mcpServers":[]}"#,
            r#"{"mcpServers":{"a":["demo"]}}"#,
            r#"[{"a":{"command":"demo"}}]"#,
            "not json",
        ] {
            assert!(matches!(
                Plan::inspect(root, &local(), Some(raw.as_bytes().to_vec())),
                Err(Issue::Format)
            ));
        }
        let mut full = br#"{"mcpServers":{}}"#.to_vec();
        full.resize(MAX_BYTES, b' ');
        assert!(matches!(
            Plan::inspect(root, &local(), Some(full)),
            Err(Issue::Limit)
        ));
    }

    #[test]
    fn a_single_conflict_blocks_the_whole_selection() {
        let conflict = br#"{"mcpServers":{"one":{"command":"changed"}}}"#.to_vec();
        let plan = Plan::inspect(Path::new("fixture"), &local(), Some(conflict)).unwrap();
        assert_eq!(plan.rows["one"], Status::Differs);
        assert_eq!(plan.rows["two"], Status::Missing);
        assert_eq!(plan.status(), Status::Differs);
        assert!(plan.after.is_empty());
        assert!(plan.backup.is_none());
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn request(root: &Path) -> super::super::deploy::Request {
        super::super::deploy::Request {
            project: 42,
            root: root.to_owned(),
            source: Source::selected(&local(), &BTreeSet::from(["one".into(), "two".into()]))
                .unwrap(),
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn confirmed_merge_preserves_existing_bytes_backs_up_and_rechecks() -> anyhow::Result<()> {
        use std::fs;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let path = root.join(".mcp.json");
        let original = "\u{feff}{\"mcpServers\":{\n \"other\" : {\"command\":\"keep\"}, \"one\":{\"command\":\"demo\"} }}\n";
        fs::write(&path, original)?;
        let pending = request(root).inspect().unwrap();
        let plan = pending.mcp.as_ref().unwrap();
        assert_eq!(plan.rows["one"], Status::Matches);
        assert_eq!(plan.rows["two"], Status::Missing);
        assert_eq!(plan.rows.len(), 2);
        assert!(!plan.backup.as_ref().unwrap().exists());
        drop(pending);
        assert_eq!(fs::read_dir(root)?.count(), 1);
        assert_eq!(fs::read_to_string(&path)?, original);
        let installed = request(root).inspect().unwrap().install().unwrap();
        let verified = installed.mcp.as_ref().unwrap();
        assert_eq!(verified.status(), Status::Matches);
        assert_eq!(
            fs::read_to_string(verified.backup.as_ref().unwrap())?,
            original
        );
        let merged = fs::read_to_string(&path)?;
        assert!(merged.starts_with(original.trim_end_matches("}}\n")));
        let actual = parse(merged.as_bytes()).unwrap();
        assert_eq!(actual.servers.len(), 3);
        assert_eq!(actual.servers["other"].command, "keep");
        assert_eq!(actual.servers["two"].args, ["x } y"]);
        assert!(!actual.servers.contains_key("not-selected"));
        assert_eq!(request(root).inspect().unwrap().status, Status::Matches);
        assert!(matches!(installed.install(), Err(Issue::Changed)));
        assert_eq!(fs::read_dir(root)?.count(), 2);
        Ok(())
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn stale_bytes_backup_collision_or_link_never_touch_the_original() -> anyhow::Result<()> {
        use std::fs;
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let path = root.join(".mcp.json");
        fs::write(&path, r#"{"mcpServers":{}}"#)?;
        let stale = request(root).inspect().unwrap();
        let changed = r#"{"mcpServers":{ }}"#;
        fs::write(&path, changed)?;
        assert!(matches!(stale.install(), Err(Issue::Changed)));
        assert_eq!(fs::read_dir(root)?.count(), 1);
        let occupied = request(root).inspect().unwrap();
        let backup = occupied.mcp.as_ref().unwrap().backup.clone().unwrap();
        fs::write(&backup, "keep me")?;
        assert!(occupied.install().is_err());
        assert_eq!(fs::read_to_string(backup)?, "keep me");
        let linked = request(root).inspect().unwrap();
        let other = root.join("other.json");
        match fs::hard_link(&path, &other) {
            Ok(()) => assert!(matches!(linked.install(), Err(Issue::Unsafe))),
            Err(e) if e.raw_os_error() == Some(32) => {
                // An open Windows directory guard can itself block link creation.
                drop(linked);
                fs::hard_link(&path, &other)?;
                assert!(matches!(request(root).inspect(), Err(Issue::Unsafe)));
            }
            Err(e) => return Err(e.into()),
        }
        assert_eq!(fs::read_to_string(&path)?, changed);
        Ok(())
    }
}
