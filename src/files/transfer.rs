//! 批量操作使用项目相对路径。先检查整组选项，复制时先写入同卷临时目录。
use super::{
    Issue, MAX_ROWS, allowed_name, is_link,
    operations::{checked_root, create_dir, create_file, rename_exclusive, write_error},
    resolve, text_buffer,
};
use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

pub(super) const CAN_TRASH: bool = cfg!(any(windows, target_os = "macos"));

fn key(path: &Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(path.to_string_lossy().to_lowercase())
    } else {
        path.to_owned()
    }
}

fn selection(root: &Path, sources: &[PathBuf]) -> Result<(Vec<PathBuf>, Vec<fs::File>), Issue> {
    if sources.is_empty() {
        return Err(Issue::Outside);
    }
    if sources.len() > MAX_ROWS {
        return Err(Issue::TooMany);
    }
    #[cfg(windows)]
    let mut pins = Vec::new();
    #[cfg(not(windows))]
    let pins = Vec::new();
    let mut paths = Vec::new();
    let mut seen = HashSet::new();
    for relative in sources {
        let parent = relative.parent().ok_or(Issue::Outside)?;
        #[cfg(windows)]
        pins.extend(super::operations::pin_parents(root, parent)?);
        let path = resolve(root, relative)?;
        if path == root
            || path.parent() != Some(resolve(root, parent)?.as_path())
            || !seen.insert(key(&path))
        {
            return Err(Issue::Outside);
        }
        paths.push(path);
    }
    if seen
        .iter()
        .any(|p| p.ancestors().skip(1).any(|a| seen.contains(a)))
    {
        return Err(Issue::Outside);
    }
    Ok((paths, pins))
}

fn absent(path: &Path) -> Result<bool, Issue> {
    match path.symlink_metadata() {
        Ok(_) => Ok(false),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(write_error(e)),
    }
}

fn copy_name(source: &Path, planned: &HashSet<PathBuf>) -> Result<PathBuf, Issue> {
    let name = source
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(Issue::InvalidName)?;
    let (stem, ext) = if source.is_file()
        && let Some(ext) = source.extension()
    {
        let len = name.len() - ext.len() - 1;
        name.split_at(len)
    } else {
        (name, "")
    };
    for i in 1..=MAX_ROWS {
        let suffix = if i == 1 {
            String::new()
        } else {
            format!(" ({i})")
        };
        let name = format!("{stem} - 副本{suffix}{ext}");
        if !allowed_name(name.as_ref()) {
            return Err(Issue::InvalidName);
        }
        let path = source.with_file_name(name);
        if !planned.contains(&key(&path)) && absent(&path)? {
            return Ok(path);
        }
    }
    Err(Issue::Conflict)
}

// 不沿用文件树的过滤结果：遇到隐藏的 .git、链接或特殊文件必须拒绝整项，不能漏复制。
fn inspect(
    source: &Path,
    copy: Option<&Path>,
    depth: usize,
    budget: &mut usize,
) -> Result<(), Issue> {
    if *budget == 0 || depth > 128 {
        return Err(Issue::TooMany);
    }
    *budget -= 1;
    let meta = source.symlink_metadata()?;
    if is_link(&meta) || !(meta.is_file() || meta.is_dir()) {
        return Err(Issue::Outside);
    }
    if meta.is_dir() {
        #[cfg(windows)]
        let _source = super::operations::pin_parents(source, Path::new(""))?;
        if let Some(path) = copy {
            create_dir(path).map_err(write_error)?;
        }
        #[cfg(windows)]
        let _dest = copy
            .map(|p| super::operations::pin_parents(p, Path::new("")))
            .transpose()?;
        for child in fs::read_dir(source)? {
            let child = child?;
            let name = child.file_name();
            if !allowed_name(&name) {
                return Err(Issue::Outside);
            }
            let out = copy.map(|p| p.join(name));
            inspect(&child.path(), out.as_deref(), depth + 1, budget)?;
        }
    } else {
        let mut input = text_buffer::open_read(source, true)?;
        let opened = input.metadata()?;
        if is_link(&opened) || !opened.is_file() || text_buffer::identity(&input)?.1 {
            return Err(Issue::Outside);
        }
        if let Some(path) = copy {
            let mut output = create_file(path).map_err(write_error)?;
            if io::copy(&mut input, &mut output).map_err(write_error)? != opened.len() {
                return Err(Issue::Changed);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                // Keep executable scripts executable without copying setuid/setgid.
                let mode = opened.permissions().mode() & 0o777;
                output
                    .set_permissions(fs::Permissions::from_mode(mode))
                    .map_err(write_error)?;
            }
        }
    }
    Ok(())
}

pub(super) fn transfer(
    root: &Path,
    sources: &[PathBuf],
    destination: &Path,
    cut: bool,
) -> Result<(), Issue> {
    let root = checked_root(root)?;
    let (sources, _pins) = selection(&root, sources)?;
    #[cfg(windows)]
    let _dest = super::operations::pin_parents(&root, destination)?;
    let dest = resolve(&root, destination)?;
    if !dest.is_dir() {
        return Err(Issue::Outside);
    }
    let mut planned = HashSet::new();
    let mut items = Vec::new();
    let dest_key = key(&dest);
    for source in sources {
        let source_key = key(&source);
        if dest_key.starts_with(&source_key) {
            return Err(Issue::Outside);
        }
        let target = if source_key.parent() == Some(&dest_key) {
            if cut {
                continue;
            }
            copy_name(&source, &planned)?
        } else {
            dest.join(source.file_name().ok_or(Issue::Outside)?)
        };
        if !planned.insert(key(&target)) || !absent(&target)? {
            return Err(Issue::Conflict);
        }
        items.push((source, target));
    }
    let stage = (!cut)
        .then(|| {
            tempfile::Builder::new()
                .prefix(".fardock-copy-")
                .tempdir_in(&dest)
        })
        .transpose()
        .map_err(write_error)?;
    #[cfg(windows)]
    let _stage = stage
        .as_ref()
        .map(|d| super::operations::pin_parents(d.path(), Path::new("")))
        .transpose()?;
    let mut budget = MAX_ROWS;
    for (i, (source, _)) in items.iter_mut().enumerate() {
        let staged = stage.as_ref().map(|d| d.path().join(i.to_string()));
        inspect(source, staged.as_deref(), 0, &mut budget)?;
        if let Some(file) = staged {
            *source = file;
        }
    }
    for (source, target) in items {
        if is_link(&source.symlink_metadata()?) {
            return Err(Issue::Outside);
        }
        rename_exclusive(&source, &target).map_err(write_error)?;
    }
    Ok(())
}

pub(super) fn trash(root: &Path, sources: &[PathBuf]) -> Result<(), Issue> {
    let root = checked_root(root)?;
    let (paths, _pins) = selection(&root, sources)?;
    let mut budget = MAX_ROWS;
    for path in &paths {
        inspect(path, None, 0, &mut budget)?;
    }
    #[cfg(windows)]
    {
        // Shell 需要独立的 STA；不改变 GPUI 后台线程已有的 COM 并发模式。
        let worker = std::thread::Builder::new().spawn(move || recycle::send(&paths))?;
        worker
            .join()
            .map_err(|_| Issue::WriteFailed)?
            .map_err(|_| Issue::WriteFailed)
    }
    #[cfg(target_os = "macos")]
    {
        for path in paths {
            crate::platform::files::trash(&path).map_err(|_| Issue::WriteFailed)?;
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    Err(Issue::WriteFailed)
}

#[cfg(windows)]
mod recycle {
    use std::{os::windows::ffi::OsStrExt, path::PathBuf};
    use windows::{
        Win32::{
            Foundation::E_ABORT,
            System::Com::{
                CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
                CoUninitialize,
            },
            UI::Shell::{
                FOF_ALLOWUNDO, FOF_NO_CONNECTED_ELEMENTS, FOF_NO_UI, FOFX_EARLYFAILURE,
                FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IFileOperationProgressSink,
                IFileOperationProgressSink_Impl, IShellItem, SHCreateItemFromParsingName,
                TSF_DELETE_RECYCLE_IF_POSSIBLE,
            },
        },
        core::{HRESULT, PCWSTR, Ref, Result, implement},
    };

    #[implement(IFileOperationProgressSink)]
    struct RecycleOnly;

    #[allow(non_snake_case)]
    impl IFileOperationProgressSink_Impl for RecycleOnly_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
            // Shell 发现目标太大或卷不支持回收时，可能再次以永久删除模式调用。
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            result: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            result.ok()
        }
        fn StartOperations(&self) -> Result<()> {
            Ok(())
        }
        fn FinishOperations(&self, result: HRESULT) -> Result<()> {
            result.ok()
        }
        fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostRenameItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            result: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            result.ok()
        }
        fn PreMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            result: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            result.ok()
        }
        fn PreCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
        ) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            result: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            result.ok()
        }
        fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> {
            Err(E_ABORT.into())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Ref<IShellItem>,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            result: HRESULT,
            _: Ref<IShellItem>,
        ) -> Result<()> {
            result.ok()
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Result<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Result<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Result<()> {
            Ok(())
        }
    }

    pub(super) fn send(paths: &[PathBuf]) -> Result<()> {
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                // SAFETY: created only after successful initialization on this thread.
                unsafe { CoUninitialize() }
            }
        }
        // SAFETY: all COM objects are local to the STA and dropped before its guard.
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let _apartment = Apartment;
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
            op.SetOperationFlags(
                FOF_NO_UI
                    | FOF_NO_CONNECTED_ELEMENTS
                    | FOF_ALLOWUNDO
                    | FOFX_RECYCLEONDELETE
                    | FOFX_EARLYFAILURE,
            )?;
            let guard: IFileOperationProgressSink = RecycleOnly.into();
            for path in paths {
                let text = path.to_str().ok_or(E_ABORT)?;
                let local = text.strip_prefix(r"\\?\").unwrap_or(text);
                if !matches!(
                    local.as_bytes(),
                    [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
                ) {
                    return Err(E_ABORT.into());
                }
                let wide: Vec<u16> = std::ffi::OsStr::new(local)
                    .encode_wide()
                    .chain([0])
                    .collect();
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None)?;
                op.DeleteItem(&item, &guard)?;
            }
            op.PerformOperations()?;
            if op.GetAnyOperationsAborted()?.as_bool()
                || paths.iter().any(|p| !matches!(super::absent(p), Ok(true)))
            {
                return Err(E_ABORT.into());
            }
        }
        Ok(())
    }

    #[test]
    fn refuses_permanent_deletion_without_touching_the_recycle_bin() {
        let guard: IFileOperationProgressSink = RecycleOnly.into();
        // SAFETY: our sink inspects flags only and never dereferences the item.
        unsafe {
            assert!(guard.PreDeleteItem(0, None).is_err());
            assert!(
                guard
                    .PreDeleteItem(TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32, None)
                    .is_ok()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "macos")]
    #[test]
    fn apfs_names_copy_edit_and_move_keep_script_mode_and_do_not_clobber() -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir()?;
        let root = home.path();
        let path = Path::new("aux:构建脚本?.sh");
        let dest = Path::new("目标 目录");
        fs::write(root.join(path), "#!/bin/sh\n")?;
        fs::set_permissions(root.join(path), fs::Permissions::from_mode(0o750))?;
        fs::create_dir(root.join(dest))?;
        transfer(root, &[path.into()], dest, false).unwrap();
        let copy = dest.join(path);
        let snapshot = super::super::read_text(root, &copy).unwrap().source;
        snapshot.save(root, &copy, "#!/bin/sh\nexit 0\n").unwrap();
        assert_eq!(
            fs::metadata(root.join(&copy))?.permissions().mode() & 0o777,
            0o750
        );
        assert_eq!(
            transfer(root, &[path.into()], dest, true),
            Err(Issue::Conflict)
        );
        assert_eq!(fs::read(root.join(path))?, b"#!/bin/sh\n");
        assert_eq!(fs::read(root.join(copy))?, b"#!/bin/sh\nexit 0\n");
        Ok(())
    }

    #[test]
    fn folders_and_unicode_files_copy_then_move_without_overwrite() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        fs::create_dir_all(root.join("src/子目录"))?;
        fs::create_dir(root.join("out"))?;
        fs::create_dir(root.join("next"))?;
        fs::write(root.join("src/子目录/图 片.bin"), [0, 0xff, 1])?;
        fs::write(root.join("README"), b"sample")?;
        let items = ["src".into(), "README".into()];
        transfer(root, &items, Path::new("out"), false).unwrap();
        assert_eq!(
            fs::read(root.join("out/src/子目录/图 片.bin"))?,
            [0, 0xff, 1]
        );
        fs::write(root.join("out/README"), b"old")?;
        assert_eq!(
            transfer(root, &items, Path::new("out"), true),
            Err(Issue::Conflict)
        );
        assert_eq!(fs::read(root.join("out/README"))?, b"old");
        transfer(root, &items, Path::new("next"), true).unwrap();
        assert_eq!(fs::read(root.join("next/README"))?, b"sample");
        assert!(root.join("next/src/子目录/图 片.bin").is_file());
        assert!(!root.join("src").exists());
        assert!(!root.join("README").exists());
        Ok(())
    }

    #[test]
    fn copies_within_parent_increment_the_suffix_and_in_place_moves_do_nothing() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        fs::create_dir(root.join("app.v2"))?;
        fs::write(root.join("index.html"), b"data")?;
        let items = ["app.v2".into(), "index.html".into()];
        for cut in [false, false, true] {
            transfer(root, &items, Path::new(""), cut).unwrap();
        }
        assert!(root.join("app.v2 - 副本").is_dir());
        assert!(root.join("app.v2 - 副本 (2)").is_dir());
        assert_eq!(fs::read(root.join("index - 副本 (2).html"))?, b"data");
        assert_eq!(fs::read_dir(root)?.count(), 6);
        Ok(())
    }

    #[test]
    fn batch_rejects_nested_git_links_overlap_and_escape_without_publishing() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        fs::create_dir_all(root.join("dir/sub/.git"))?;
        fs::create_dir(root.join("dest"))?;
        fs::write(root.join("good"), b"data")?;
        fs::hard_link(root.join("good"), root.join("alias"))?;
        for source in ["alias", "good"] {
            assert_eq!(
                transfer(root, &[source.into()], Path::new("dest"), false),
                Err(Issue::Outside)
            );
        }
        fs::remove_file(root.join("alias"))?;
        for items in [
            vec!["good".into(), "dir".into()],
            vec!["good".into(), "good".into()],
            vec!["dir".into(), "dir/sub".into()],
            vec!["".into()],
            vec!["../outside".into()],
            vec![root.join("dir")],
        ] {
            for cut in [false, true] {
                assert_eq!(
                    transfer(root, &items, Path::new("dest"), cut),
                    Err(Issue::Outside)
                );
            }
            assert_eq!(trash(root, &items), Err(Issue::Outside));
        }
        assert_eq!(
            transfer(root, &["dir".into()], Path::new("dir/sub"), false),
            Err(Issue::Outside)
        );
        assert!(root.join("dir/sub/.git").is_dir());
        assert_eq!(fs::read(root.join("good"))?, b"data");
        assert_eq!(fs::read_dir(root.join("dest"))?.count(), 0);
        Ok(())
    }

    #[test]
    fn nested_symlink_cannot_escape_project_or_leave_staging_files() -> io::Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path();
        fs::create_dir(root.join("dir"))?;
        fs::create_dir(root.join("out"))?;
        let path = root.join("dir/link");
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(root, &path).is_err() {
            return Ok(());
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(root, &path)?;
        for cut in [false, true] {
            assert_eq!(
                transfer(root, &["dir".into()], Path::new("out"), cut),
                Err(Issue::Outside)
            );
        }
        assert_eq!(fs::read_dir(root.join("out"))?.count(), 0);
        Ok(())
    }
}
