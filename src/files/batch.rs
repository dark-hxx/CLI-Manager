//! A batch is deliberately not a transaction. Only named conflicts survive a
//! confirmation; successful items are never run twice, including external imports.
use super::{
    operations::{checked_root, create_dir, create_file, rename_exclusive, write_error},
    transfer::{absent, inspect, key},
    *,
};
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    sync::Weak,
    time::SystemTime,
};

pub(super) enum Mode {
    Copy,
    Move,
    External,
    Screenshot(Vec<u8>),
    Create(bool),
    Rename,
    Trash,
}

impl Mode {
    pub(super) fn removes_source(&self) -> bool {
        matches!(self, Self::Move | Self::Rename | Self::Trash)
    }
}

#[derive(PartialEq, Eq)]
struct Stamp {
    id: (u64, u64),
    modified: SystemTime,
    len: u64,
    folder: bool,
}

fn stamp(path: &Path) -> Result<Stamp, Issue> {
    let m = path.symlink_metadata()?;
    if is_link(&m) || !(m.is_file() || m.is_dir()) {
        return Err(Issue::Outside);
    }
    #[cfg(windows)]
    let file = if m.is_dir() {
        operations::pin_parents(path, Path::new(""))?
            .pop()
            .ok_or(Issue::Outside)?
    } else {
        text_buffer::open_read(path, false)?
    };
    #[cfg(not(windows))]
    let file = text_buffer::open_read(path, false)?;
    let (id, linked) = text_buffer::identity(&file)?;
    let m = file.metadata()?;
    if is_link(&m) || (!m.is_dir() && linked) {
        return Err(Issue::Outside);
    }
    Ok(Stamp {
        id,
        modified: m.modified()?,
        len: m.len(),
        folder: m.is_dir(),
    })
}

// Include children: modifying a file does not update the directory's mtime.
fn snapshot(path: &Path, budget: &mut usize) -> Result<HashMap<PathBuf, Stamp>, Issue> {
    let mut map = HashMap::new();
    let mut todo = vec![(path.to_owned(), 0)];
    while let Some((next, depth)) = todo.pop() {
        if depth > 128 || *budget == 0 {
            return Err(Issue::TooMany);
        }
        *budget -= 1;
        let s = stamp(&next)?;
        if s.folder {
            #[cfg(windows)]
            let _guard = operations::pin_parents(&next, Path::new(""))?;
            for child in fs::read_dir(&next)? {
                let child = child?;
                if !allowed_name(&child.file_name()) {
                    return Err(Issue::Outside);
                }
                if todo.len() >= *budget {
                    return Err(Issue::TooMany);
                }
                todo.push((child.path(), depth + 1));
            }
        }
        map.insert(next, s);
    }
    Ok(map)
}

struct Conflict {
    source: Option<Stamp>,
    previous: HashMap<PathBuf, Stamp>,
}

pub(super) struct Item {
    pub from: PathBuf,
    pub to: PathBuf,
    conflict: Option<Conflict>,
}

impl Item {
    pub(super) fn new(from: PathBuf, to: PathBuf) -> Self {
        Self {
            from,
            to,
            conflict: None,
        }
    }
}

pub(crate) struct Replacements {
    pub(super) project: u64,
    pub(super) root: PathBuf,
    pub(super) mode: Mode,
    pub(super) items: Vec<Item>,
    pub(super) cut_revision: Option<u64>,
    protected: HashSet<PathBuf>,
}

pub(super) struct Report {
    pub done: Vec<Item>,
    pub skipped: Vec<PathBuf>,
    pub failed: Vec<(PathBuf, Issue)>,
    pub retry: Replacements,
}

impl Replacements {
    pub(super) fn new(project: u64, root: PathBuf, mode: Mode, items: Vec<Item>) -> Self {
        Self {
            project,
            root,
            mode,
            items,
            cut_revision: None,
            protected: HashSet::new(),
        }
    }

    pub(crate) fn description(&self, ui: &Workspace) -> String {
        let names = self
            .items
            .iter()
            .take(3)
            .map(|item| {
                let path = item.to.to_string_lossy();
                match path.char_indices().rev().nth(62) {
                    Some((start, _)) if start > 0 => format!("…{}", &path[start..]),
                    _ => path.into_owned(),
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let more = if self.items.len() > 3 { "\n…" } else { "" };
        format!(
            "{} {}\n{names}{more}\n{}",
            ui.t("仅替换冲突项：", "Conflicts only:"),
            self.items.len(),
            ui.t(
                "同名目录将整体替换，不合并。旧内容先移至回收站，无法回收则跳过。取消不撤销已完成的操作。",
                "Folders are replaced, not merged. Old items must go to Trash first. Cancel keeps completed changes."
            )
        )
    }

    /// 远程只提供移到回收站，其他批量操作的入口不会出现。
    fn run_remote(mut self, place: &Place, locked: &[PathBuf], owner: Weak<()>) -> Report {
        let mut done = Vec::new();
        let mut failed = Vec::new();
        for item in std::mem::take(&mut self.items) {
            if owner.strong_count() == 0 {
                break;
            }
            let result = if !matches!(self.mode, Mode::Trash) {
                Err(Issue::Outdated)
            } else if locked.iter().any(|p| p.starts_with(&item.from)) {
                Err(Issue::Unsaved)
            } else {
                remote::trash(place, &item.from)
            };
            match result {
                Ok(()) => done.push(item),
                Err(issue) => failed.push((item.to, issue)),
            }
        }
        Report {
            done,
            skipped: Vec::new(),
            failed,
            retry: self,
        }
    }

    pub(super) fn run(mut self, locked: &[PathBuf], owner: Weak<()>) -> Report {
        if let Some(place) = Place::parse(&self.root) {
            return self.run_remote(&place, locked, owner);
        }
        let items = std::mem::take(&mut self.items);
        let mut counts = HashMap::new();
        let mut done = Vec::new();
        let mut skipped = Vec::new();
        let mut failed = Vec::new();
        let mut budget = MAX_ROWS;
        let mut target_budget = MAX_ROWS;
        let root = checked_root(&self.root);
        let base = root.as_deref().unwrap_or(&self.root);
        for item in &items {
            *counts.entry(key(&item.to)).or_insert(0usize) += 1;
            if !item.from.as_os_str().is_empty() && !matches!(self.mode, Mode::Trash) {
                // Compare canonical paths even if the clipboard uses another spelling
                // (e.g. Windows verbatim paths or a short filename).
                let path = if matches!(self.mode, Mode::External) {
                    external(&item.from).unwrap_or_else(|_| item.from.clone())
                } else {
                    base.join(&item.from)
                };
                self.protected
                    .extend(key(&path).ancestors().map(Path::to_owned));
            }
        }
        let locked: Vec<_> = locked.iter().map(|p| key(p)).collect();
        for mut item in items {
            if owner.strong_count() == 0 {
                break;
            }
            let dest = key(&item.to);
            let src = key(&item.from);
            let same = src == dest;
            let result = if counts[&dest] > 1 {
                Err(Issue::Duplicate)
            } else if same && matches!(self.mode, Mode::Move) {
                skipped.push(item.from);
                continue;
            } else if same && !matches!(self.mode, Mode::Trash) {
                Err(Issue::SamePath)
            } else if locked.iter().any(|p| {
                p.starts_with(&dest) || (self.mode.removes_source() && p.starts_with(&src))
            }) {
                Err(Issue::Unsaved)
            } else if !matches!(self.mode, Mode::Trash)
                && self.protected.contains(&key(&base.join(&item.to)))
            {
                Err(Issue::Outside)
            } else {
                root.as_ref().map_err(|e| *e).and_then(|root| {
                    execute(
                        root,
                        &self.mode,
                        &mut item,
                        &mut budget,
                        &mut target_budget,
                        |path| {
                            if owner.strong_count() == 0 {
                                return Err(Issue::Changed);
                            }
                            let mut remaining = MAX_ROWS;
                            transfer::trash(root, &[path.to_owned()], &mut remaining)
                        },
                    )
                })
            };
            match result {
                Ok(()) => done.push(item),
                Err(Issue::Conflict) if item.conflict.is_some() => self.items.push(item),
                Err(e) => failed.push((item.to, e)),
            }
        }
        Report {
            done,
            skipped,
            failed,
            retry: self,
        }
    }
}

fn external(path: &Path) -> Result<PathBuf, Issue> {
    #[cfg(target_os = "macos")]
    let physical = crate::platform::paths::physical(path);
    #[cfg(target_os = "macos")]
    let path = physical.as_deref().unwrap_or(path);
    if path.file_name().is_none()
        || crate::local_fs::local_drive_metadata(path)
            .or_else(|| crate::wsl::metadata(path))
            .is_none()
    {
        return Err(Issue::Outside);
    }
    checked_root(path)
}

fn execute(
    root: &Path,
    mode: &Mode,
    item: &mut Item,
    budget: &mut usize,
    target_budget: &mut usize,
    recycle: impl FnOnce(&Path) -> Result<(), Issue>,
) -> Result<(), Issue> {
    let parent = item.to.parent().ok_or(Issue::Outside)?;
    let name = item
        .to
        .file_name()
        .filter(|s| allowed_name(s))
        .ok_or(Issue::InvalidName)?;
    #[cfg(windows)]
    let _dest = operations::pin_parents(root, parent)?;
    let dir = resolve(root, parent)?;
    if !dir.is_dir() {
        return Err(Issue::Outside);
    }
    let target = dir.join(name);
    if matches!(mode, Mode::Trash) {
        return transfer::trash(root, std::slice::from_ref(&item.from), budget);
    }
    let mut _pins = Vec::<fs::File>::new();
    let source = match mode {
        Mode::External => {
            let path = external(&item.from)?;
            #[cfg(windows)]
            {
                _pins =
                    operations::pin_parents(path.parent().ok_or(Issue::Outside)?, Path::new(""))?;
            }
            Some(path)
        }
        Mode::Copy | Mode::Move | Mode::Rename => {
            let (mut paths, held) = transfer::selection(root, std::slice::from_ref(&item.from))?;
            _pins = held;
            paths.pop()
        }
        _ => None,
    };
    if let Some(path) = &source {
        let from = key(path);
        if key(&target) == from {
            return Err(Issue::SamePath);
        }
        if key(&dir).starts_with(&from) || from.starts_with(key(&target)) {
            return Err(Issue::Outside);
        }
    }
    let expected = item.conflict.take();
    if expected.is_none() && !absent(&target)? {
        if key(&resolve(root, &item.to)?) != key(&target) {
            return Err(Issue::Outside);
        }
        let previous = snapshot(&target, target_budget)?;
        let source = source.as_deref().map(stamp).transpose()?;
        if previous
            .get(&target)
            .is_some_and(|s| source.as_ref().is_some_and(|f| f.id == s.id))
        {
            return Err(Issue::SamePath);
        }
        item.conflict = Some(Conflict { source, previous });
        return Err(Issue::Conflict);
    }
    if expected.is_none() && matches!(mode, Mode::Rename | Mode::Create(_)) {
        return Err(Issue::Changed);
    }
    let stage = (!mode.removes_source())
        .then(|| {
            tempfile::Builder::new()
                .prefix(".cli-manager-copy-")
                .tempdir_in(&dir)
        })
        .transpose()
        .map_err(write_error)?;
    #[cfg(windows)]
    let _stage = stage
        .as_ref()
        .map(|s| operations::pin_parents(s.path(), Path::new("")))
        .transpose()?;
    let prepared = if let Some(stage) = &stage {
        let staged = stage.path().join("item");
        match mode {
            Mode::Screenshot(bytes) => {
                let image = crate::input::clipboard_image(bytes).ok_or(Issue::Unsupported)?;
                let mut file = create_file(&staged).map_err(write_error)?;
                image
                    .write_to(&mut file, image::ImageFormat::Png)
                    .map_err(|_| Issue::WriteFailed)?;
                file.flush().map_err(write_error)?;
            }
            Mode::Create(true) => create_dir(&staged).map_err(write_error)?,
            Mode::Create(false) => {
                create_file(&staged).map_err(write_error)?;
            }
            _ => inspect(
                source.as_deref().ok_or(Issue::Outside)?,
                Some(&staged),
                0,
                budget,
            )?,
        }
        staged
    } else {
        let path = source.as_ref().ok_or(Issue::Outside)?;
        inspect(path, None, 0, budget)?;
        path.clone()
    };
    if is_link(&prepared.symlink_metadata()?) {
        return Err(Issue::Outside);
    }
    if let Some(old) = expected {
        if snapshot(&target, target_budget)? != old.previous
            || source.as_deref().map(stamp).transpose()? != old.source
            || resolve(root, parent)? != dir
        {
            return Err(Issue::Changed);
        }
        recycle(&item.to)?;
        // A concurrent writer can recreate the target even after recycling.
        // Never overwrite the newcomer; tell the user where the original went.
        return rename_exclusive(&prepared, &target).map_err(|_| Issue::ReplaceFailed);
    }
    rename_exclusive(&prepared, &target).map_err(write_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn run(root: &Path, mode: Mode, items: &[(&str, &str)], locked: &[PathBuf]) -> Report {
        let owner = Arc::new(());
        let batch = Replacements::new(
            1,
            root.into(),
            mode,
            items
                .iter()
                .map(|(from, to)| Item::new(from.into(), to.into()))
                .collect(),
        );
        batch.run(locked, Arc::downgrade(&owner))
    }

    #[test]
    fn partial_move_retries_only_conflicts_and_checks_for_new_edits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("out")).unwrap();
        for name in ["a", "b", "c", "out/a"] {
            fs::write(root.join(name), name).unwrap();
        }
        let mut report = run(
            root,
            Mode::Move,
            &[
                ("a", "out/a"),
                ("b", "out/b"),
                ("c", "out/c"),
                ("out/z", "out/z"),
            ],
            &["c".into()],
        );
        assert_eq!(report.done.len(), 1);
        assert_eq!(report.skipped, [PathBuf::from("out/z")]);
        assert_eq!(report.failed, [(PathBuf::from("out/c"), Issue::Unsaved)]);
        assert_eq!(report.retry.items.len(), 1);
        assert_eq!(fs::read_to_string(root.join("out/b")).unwrap(), "b");
        assert!(!root.join("b").exists() && root.join("c").exists());
        fs::write(root.join("out/a"), "new content").unwrap();
        let err = execute(
            &checked_root(root).unwrap(),
            &Mode::Move,
            &mut report.retry.items[0],
            &mut 100,
            &mut 100,
            |_| panic!("must not recycle changed target"),
        );
        assert_eq!(err, Err(Issue::Changed));
        assert_eq!(
            fs::read_to_string(root.join("out/a")).unwrap(),
            "new content"
        );
        assert!(root.join("a").exists());
    }

    #[test]
    fn duplicate_names_nested_targets_and_selected_sources_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for path in ["a", "b", "dst", "dst/keep"] {
            fs::create_dir(root.join(path)).unwrap();
        }
        for path in ["a/foo", "b/foo", "dst/keep/x", "a/keep"] {
            fs::write(root.join(path), "safe").unwrap();
        }
        let report = run(
            root,
            Mode::Copy,
            &[
                ("a/foo", "dst/foo"),
                ("b/foo", "dst/foo"),
                ("a/keep", "dst/keep"),
                ("dst/keep/x", "dst/x"),
            ],
            &[],
        );
        assert_eq!(report.failed.len(), 3);
        assert_eq!(report.done.len(), 1);
        assert!(report.retry.items.is_empty());
        assert!(!root.join("dst/foo").exists());
        assert_eq!(fs::read_to_string(root.join("dst/keep/x")).unwrap(), "safe");
        let report = run(root, Mode::Move, &[("dst", "dst/keep/dst")], &[]);
        assert_eq!(report.failed[0].1, Issue::Outside);
    }

    #[test]
    fn clipboard_sources_inside_the_project_protect_their_parents() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::create_dir_all(root.join("out/keep")).unwrap();
        fs::write(root.join("out/keep/a"), "one").unwrap();
        fs::write(root.join("keep"), "two").unwrap();
        let file = root.join("out/keep/a");
        let other = root.join("keep");
        let report = run(
            root,
            Mode::External,
            &[
                (other.to_str().unwrap(), "out/keep"),
                (file.to_str().unwrap(), "out/a"),
            ],
            &[],
        );
        assert!(report.retry.items.is_empty());
        assert_eq!(report.failed, [(PathBuf::from("out/keep"), Issue::Outside)]);
        assert_eq!(fs::read_to_string(root.join("out/a")).unwrap(), "one");
        assert!(file.is_file());
    }

    #[test]
    fn rename_confirmation_checks_the_source_and_the_destination_again() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        fs::write(root.join("old"), "one").unwrap();
        fs::write(root.join("new"), "two").unwrap();
        let mut report = run(root, Mode::Rename, &[("old", "new")], &[]);
        fs::write(root.join("old"), "changed since dialog").unwrap();
        let result = execute(
            &checked_root(root).unwrap(),
            &Mode::Rename,
            &mut report.retry.items[0],
            &mut 10,
            &mut 10,
            |_| panic!("source changed"),
        );
        assert_eq!(result, Err(Issue::Changed));
        assert_eq!(fs::read_to_string(root.join("new")).unwrap(), "two");
    }

    #[test]
    fn external_directory_replaces_instead_of_merging_and_never_removes_source() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("project");
        let incoming = home.path().join("资料");
        fs::create_dir_all(root.join("资料")).unwrap();
        fs::create_dir(&incoming).unwrap();
        fs::write(root.join("资料/旧"), "before").unwrap();
        fs::write(incoming.join("新"), "after").unwrap();
        let mut report = run(
            &root,
            Mode::External,
            &[(incoming.to_str().unwrap(), "资料")],
            &[],
        );
        assert_eq!(report.retry.items.len(), 1);
        assert!(root.join("资料/旧").exists());
        // Like real mutations, the recycle stand-in needs physical parents.
        // macOS tempfile paths can start with /var, rejected by NOFOLLOW_ANY.
        let project = checked_root(&root).unwrap();
        let saved = checked_root(home.path()).unwrap().join("saved");
        execute(
            &project,
            &Mode::External,
            &mut report.retry.items[0],
            &mut 100,
            &mut 100,
            |p| {
                rename_exclusive(&project.join(p), &saved).expect("move original to test trash");
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(fs::read_to_string(root.join("资料/新")).unwrap(), "after");
        assert!(!root.join("资料/旧").exists());
        assert_eq!(fs::read_to_string(saved.join("旧")).unwrap(), "before");
        assert_eq!(fs::read_to_string(incoming.join("新")).unwrap(), "after");
    }

    #[test]
    fn late_destination_is_not_clobbered_after_recycling() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("old"), "source").unwrap();
        fs::write(root.join("new"), "original").unwrap();
        let mut report = run(root, Mode::Rename, &[("old", "new")], &[]);
        let result = execute(
            &checked_root(root).unwrap(),
            &Mode::Rename,
            &mut report.retry.items[0],
            &mut 10,
            &mut 10,
            |path| {
                fs::rename(root.join(path), root.join("saved"))?;
                fs::write(root.join(path), "concurrent")?;
                Ok(())
            },
        );
        assert_eq!(result, Err(Issue::ReplaceFailed));
        for (name, text) in [
            ("old", "source"),
            ("new", "concurrent"),
            ("saved", "original"),
        ] {
            assert_eq!(fs::read_to_string(root.join(name)).unwrap(), text);
        }
    }

    #[test]
    fn cancel_and_recycle_failure_preserve_files_and_leave_no_staging_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("target"), "old").unwrap();
        for mode in [Mode::Create(true), Mode::Create(false)] {
            let mut report = run(root, mode, &[("", "target")], &[]);
            let retry = &mut report.retry;
            assert_eq!(retry.items.len(), 1);
            assert_eq!(fs::read_to_string(root.join("target")).unwrap(), "old");
            assert_eq!(
                execute(
                    &checked_root(root).unwrap(),
                    &retry.mode,
                    &mut retry.items[0],
                    &mut 20,
                    &mut 20,
                    |_| Err(Issue::WriteFailed)
                ),
                Err(Issue::WriteFailed)
            );
            assert_eq!(fs::read_dir(root).unwrap().count(), 1);
            assert_eq!(fs::read_to_string(root.join("target")).unwrap(), "old");
        }
    }

    #[test]
    fn clipboard_bitmap_is_reencoded_as_png_and_bad_data_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut bytes = io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 2)
            .write_to(&mut bytes, image::ImageFormat::Bmp)
            .unwrap();
        let report = run(
            dir.path(),
            Mode::Screenshot(bytes.into_inner()),
            &[("", "screen.png")],
            &[],
        );
        assert_eq!(report.done.len(), 1);
        let raw = fs::read(dir.path().join("screen.png")).unwrap();
        assert_eq!(image::guess_format(&raw).unwrap(), image::ImageFormat::Png);
        assert_eq!(image::load_from_memory(&raw).unwrap().width(), 3);
        let report = run(
            dir.path(),
            Mode::Screenshot(vec![0u8; 8]),
            &[("", "bad.png")],
            &[],
        );
        assert_eq!(report.failed.len(), 1);
        assert!(!dir.path().join("bad.png").exists());
    }

    #[test]
    fn stale_owner_and_a_dirty_target_abort_without_changes() {
        let home = tempfile::tempdir().unwrap();
        fs::create_dir(home.path().join("dest")).unwrap();
        fs::write(home.path().join("f"), "data").unwrap();
        let mut batch = Replacements::new(
            1,
            home.path().into(),
            Mode::Move,
            vec![Item::new("f".into(), "dest/f".into())],
        );
        assert!(batch.run(&[], Weak::new()).done.is_empty());
        batch = Replacements::new(
            1,
            home.path().into(),
            Mode::Move,
            vec![Item::new("f".into(), "dest/f".into())],
        );
        let owner = Arc::new(());
        assert_eq!(
            batch.run(&["dest/f".into()], Arc::downgrade(&owner)).failed[0].1,
            Issue::Unsaved
        );
        assert!(home.path().join("f").exists());
        assert!(!home.path().join("dest/f").exists());
    }
}
