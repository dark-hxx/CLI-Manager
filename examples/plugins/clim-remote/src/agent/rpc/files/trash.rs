//! 移到系统回收站。没有回收站的系统直接拒绝，不改成永久删除。
use super::*;

/// 逐项核对选中的内容最多看多少个文件。
#[cfg(windows)]
const MAX_ITEMS: usize = 20_000;

#[cfg(not(windows))]
pub(super) fn send(_: &Root, _: &[String]) -> Result<Reply, Fault> {
    Err(Fault::NoTrash)
}

#[cfg(windows)]
pub(super) fn send(root: &Root, rels: &[String]) -> Result<Reply, Fault> {
    if rels.is_empty() || rels.len() > MAX_PATHS {
        return Err(Fault::TooMany);
    }
    let mut pins = Vec::new();
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut budget = MAX_ITEMS;
    for rel in rels {
        if rel.is_empty() {
            return Err(Fault::Outside);
        }
        let (parent, _) = split(rel);
        pins.push(super::write::pin(root, parent)?);
        let path = root.resolve(rel)?;
        inspect(&path, 0, &mut budget)?;
        paths.push(path);
    }
    // 同时选中目录和其中的文件时，删目录就够了。
    paths.sort();
    paths.dedup_by(|next, kept| next.starts_with(kept));
    // Shell 需要独立的 STA，不改变调用线程的 COM 模式。
    std::thread::Builder::new()
        .spawn(move || recycle::send(&paths))?
        .join()
        .map_err(|_| Fault::WriteFailed)?
        .map_err(|_| Fault::WriteFailed)?;
    Ok(json!({}).into())
}

/// 含嵌套仓库、链接或特殊文件时整项拒绝。
#[cfg(windows)]
fn inspect(path: &Path, depth: usize, budget: &mut usize) -> Result<(), Fault> {
    if *budget == 0 || depth > 128 {
        return Err(Fault::TooMany);
    }
    *budget -= 1;
    let meta = path.symlink_metadata()?;
    if is_link(&meta) || !(meta.is_file() || meta.is_dir()) {
        return Err(Fault::Outside);
    }
    if meta.is_dir() {
        for child in fs::read_dir(path)? {
            let child = child?;
            if !child.file_name().to_str().is_some_and(allowed_name) {
                return Err(Fault::Outside);
            }
            inspect(&child.path(), depth + 1, budget)?;
        }
    }
    Ok(())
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
                // SAFETY: 只在本线程初始化成功后才创建。
                unsafe { CoUninitialize() }
            }
        }
        // SAFETY: COM 对象都在本 STA 内，先于 Apartment 释放。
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
                || paths.iter().any(|p| p.symlink_metadata().is_ok())
            {
                return Err(E_ABORT.into());
            }
        }
        Ok(())
    }
}
