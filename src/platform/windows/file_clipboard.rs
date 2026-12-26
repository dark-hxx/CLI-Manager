//! GPUI's Windows clipboard writer ignores ExternalPaths. Copy uses an
//! immediate CF_HDROP; cut uses the Shell data object on GPUI's OLE STA so
//! Explorer, not the application, owns the move and its completion callback.
use std::{
    cell::Cell,
    mem::ManuallyDrop,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
};
use windows::Win32::{
    Foundation::HGLOBAL,
    System::{
        Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL},
        Ole::{CF_DIB, CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_MOVE, OleSetClipboard},
    },
    UI::Shell::{Common::ITEMIDLIST, ILCreateFromPathW, ILFindLastID, ILFree, SHCreateDataObject},
};
use windows_sys::Win32::{
    Foundation::{GlobalFree, HANDLE, HWND},
    System::{
        DataExchange::{
            CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardOwner,
            GetClipboardSequenceNumber, IsClipboardFormatAvailable, OpenClipboard,
            RegisterClipboardFormatW, SetClipboardData,
        },
        Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock},
    },
    UI::{
        Input::KeyboardAndMouse::GetActiveWindow,
        Shell::{DROPFILES, DragQueryFileW},
        WindowsAndMessaging::GetWindowThreadProcessId,
    },
};

const FILES: u32 = CF_HDROP.0 as u32;
const MAX_FILES: usize = 4096;

pub(crate) fn revision() -> Option<u64> {
    let seq = unsafe { GetClipboardSequenceNumber() };
    (seq != 0).then_some(u64::from(seq))
}

struct Clipboard;

impl Clipboard {
    fn open(owner: HWND) -> Result<Self, ()> {
        if unsafe { OpenClipboard(owner) } == 0 {
            return Err(());
        }
        Ok(Self)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}

pub(crate) fn read_paths() -> Result<Vec<PathBuf>, ()> {
    let _clipboard = Clipboard::open(ptr::null_mut())?;
    if unsafe { IsClipboardFormatAvailable(FILES) } == 0 {
        return Ok(Vec::new());
    }
    // DragQueryFileW accepts the borrowed HDROP, not a GlobalLock pointer.
    let drop = unsafe { GetClipboardData(FILES) };
    if drop.is_null() {
        return Err(());
    }
    paths_from_drop(drop)
}

fn paths_from_drop(drop: HANDLE) -> Result<Vec<PathBuf>, ()> {
    let count = unsafe { DragQueryFileW(drop, u32::MAX, ptr::null_mut(), 0) };
    if count == 0 || count as usize > MAX_FILES {
        return Err(());
    }
    let mut paths = Vec::with_capacity(count as usize);
    let mut budget = 4 * 1024 * 1024;
    for index in 0..count {
        let len = unsafe { DragQueryFileW(drop, index, ptr::null_mut(), 0) };
        if len == 0 || len > 32767 || len > budget {
            return Err(());
        }
        budget -= len;
        let mut name = vec![0u16; len as usize + 1];
        if unsafe { DragQueryFileW(drop, index, name.as_mut_ptr(), len + 1) } != len {
            return Err(());
        }
        let path = PathBuf::from(String::from_utf16(&name[..len as usize]).map_err(|_| ())?);
        if !path.is_absolute() || path.file_name().is_none() {
            return Err(());
        }
        paths.push(path);
    }
    Ok(paths)
}

struct Block(HANDLE);

impl Block {
    fn new(bytes: &[u8]) -> Result<Self, ()> {
        // SAFETY: allocation has exactly bytes.len() bytes; the lock is
        // released before the handle can be handed to the Shell or USER32.
        unsafe {
            let memory = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            if memory.is_null() {
                return Err(());
            }
            let block = Self(memory);
            let dest = GlobalLock(memory);
            if dest.is_null() {
                return Err(());
            }
            ptr::copy_nonoverlapping(bytes.as_ptr(), dest.cast(), bytes.len());
            GlobalUnlock(memory);
            Ok(block)
        }
    }
}

impl Drop for Block {
    fn drop(&mut self) {
        unsafe {
            GlobalFree(self.0);
        }
    }
}

fn shell_path(path: &Path) -> Result<PathBuf, ()> {
    let raw = path.to_str().ok_or(())?;
    let path = if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else {
        PathBuf::from(raw.strip_prefix(r"\\?\").unwrap_or(raw))
    };
    if !path.is_absolute() || path.file_name().is_none() || raw.contains('\0') {
        return Err(());
    }
    Ok(path)
}

fn file_block(paths: &[PathBuf]) -> Result<Block, ()> {
    // DROPFILES is a packed structure. Zero pt and fNC, set byte offset
    // and fWide; each UTF-16 name and the list have a terminating NUL.
    let mut bytes = vec![0u8; size_of::<DROPFILES>()];
    bytes[..4].copy_from_slice(&(size_of::<DROPFILES>() as u32).to_le_bytes());
    bytes[std::mem::offset_of!(DROPFILES, fWide)] = 1;
    for path in paths {
        bytes.extend(
            path.as_os_str()
                .encode_wide()
                .chain([0])
                .flat_map(u16::to_le_bytes),
        );
        if bytes.len() > 8 * 1024 * 1024 {
            return Err(());
        }
    }
    bytes.extend([0, 0]);
    Block::new(&bytes)
}

fn publish_copy(paths: &[PathBuf]) -> Result<u64, ()> {
    let files = file_block(paths)?;
    let effect = Block::new(&DROPEFFECT_COPY.0.to_le_bytes())?;
    let format = effect_format()?;
    let owner = unsafe { GetActiveWindow() };
    if owner.is_null() {
        return Err(());
    }
    let _clipboard = Clipboard::open(owner)?;
    // Each successful SetClipboardData transfers the corresponding block.
    unsafe {
        if EmptyClipboard() == 0 || SetClipboardData(FILES, files.0).is_null() {
            return Err(());
        }
        std::mem::forget(files);
        if SetClipboardData(format, effect.0).is_null() {
            // Don't leave a file list without its explicit copy semantics.
            EmptyClipboard();
            return Err(());
        }
        std::mem::forget(effect);
    }
    revision().ok_or(())
}

/// 发布一张内存位图。`dib` 是 BITMAPINFOHEADER 加像素。
/// 不能改传 CreateDIBSection 的 HBITMAP：它的像素只映射在本进程，SetClipboardData
/// 会报告成功，但其它程序拿到的是无效句柄。CF_DIB 由系统自动合成 CF_BITMAP。
pub(crate) fn publish_image(owner: HWND, dib: &[u8]) -> Result<(), ()> {
    let image = Block::new(dib)?;
    let _clipboard = Clipboard::open(owner)?;
    unsafe {
        if EmptyClipboard() == 0 || SetClipboardData(CF_DIB.0 as u32, image.0).is_null() {
            return Err(());
        }
    }
    std::mem::forget(image);
    Ok(())
}

fn effect_format() -> Result<u32, ()> {
    let id = unsafe { RegisterClipboardFormatW(windows_sys::w!("Preferred DropEffect")) };
    (id != 0).then_some(id).ok_or(())
}

struct Item(*mut ITEMIDLIST);

impl Item {
    fn new(path: &Path) -> Result<Self, ()> {
        let name = path
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let pidl = unsafe { ILCreateFromPathW(windows_core::PCWSTR(name.as_ptr())) };
        if pidl.is_null() {
            return Err(());
        }
        Ok(Self(pidl))
    }
}

impl Drop for Item {
    fn drop(&mut self) {
        unsafe {
            ILFree(Some(self.0));
        }
    }
}

fn shell_cut(paths: &[PathBuf]) -> Result<IDataObject, ()> {
    let parent = paths.first().and_then(|path| path.parent()).ok_or(())?;
    if paths.iter().any(|p| p.parent() != Some(parent)) {
        return Err(());
    }
    let folder = Item::new(parent)?;
    let items = paths
        .iter()
        .map(|path| Item::new(path))
        .collect::<Result<Vec<_>, _>>()?;
    // Child IDs borrow their parent PIDL memory until SHCreateDataObject returns.
    let children = items
        .iter()
        .map(|item| unsafe { ILFindLastID(item.0).cast_const() })
        .collect::<Vec<_>>();
    if children.iter().any(|c| c.is_null()) {
        return Err(());
    }
    let object: IDataObject =
        unsafe { SHCreateDataObject(Some(folder.0), Some(&children), None::<&IDataObject>) }
            .map_err(|_| ())?;
    let format = FORMATETC {
        cfFormat: effect_format()? as u16,
        ptd: ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    let effect = Block::new(&DROPEFFECT_MOVE.0.to_le_bytes())?;
    let medium = STGMEDIUM {
        tymed: format.tymed,
        u: STGMEDIUM_0 {
            hGlobal: HGLOBAL(effect.0),
        },
        pUnkForRelease: ManuallyDrop::new(None),
    };
    unsafe { object.SetData(&format, &medium, true) }.map_err(|_| ())?;
    std::mem::forget(effect);
    Ok(object)
}

thread_local! {
    static CUT: Cell<Option<(u64, HWND)>> = const { Cell::new(None) };
}

/// Called on the GUI thread with already validated absolute project paths.
pub(crate) fn publish(paths: &[PathBuf], cut: bool) -> Result<u64, ()> {
    if paths.is_empty() || paths.len() > MAX_FILES {
        return Err(());
    }
    let paths = paths
        .iter()
        .map(|path| shell_path(path))
        .collect::<Result<Vec<_>, _>>()?;
    if !cut {
        return publish_copy(&paths);
    }
    let data = shell_cut(&paths)?;
    // GPUI initializes OLE on this thread. Do not flush the data object:
    // Explorer must be able to call it after performing a Shell move.
    unsafe { OleSetClipboard(&data) }.map_err(|_| ())?;
    let seq = revision().ok_or(())?;
    let owner = unsafe { GetClipboardOwner() };
    let mut process = 0;
    if owner.is_null()
        || unsafe { GetWindowThreadProcessId(owner, &mut process) } == 0
        || process != std::process::id()
    {
        return Err(());
    }
    CUT.set(Some((seq, owner)));
    Ok(seq)
}

/// After a completed internal move only. Never clear a newer user clipboard.
pub(crate) fn clear_cut(expected: u64) {
    let Some((seq, owner)) = CUT.get() else {
        return;
    };
    if seq != expected {
        return;
    }
    let Ok(_clipboard) = Clipboard::open(ptr::null_mut()) else {
        return;
    };
    if revision() == Some(seq) && unsafe { GetClipboardOwner() } == owner {
        unsafe {
            EmptyClipboard();
        }
    }
    CUT.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_cut_has_native_move_effect_without_publishing() {
        use windows::Win32::System::Ole::{OleInitialize, OleUninitialize, ReleaseStgMedium};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("文 件.txt");
        std::fs::write(&path, b"source").unwrap();
        // Use an isolated STA. Never call OleSetClipboard or read the user clipboard.
        std::thread::spawn(move || {
            unsafe { OleInitialize(None).unwrap() };
            let object = shell_cut(&[path]).unwrap();
            let format = FORMATETC {
                cfFormat: effect_format().unwrap() as u16,
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
                ..Default::default()
            };
            let effect = unsafe {
                let mut medium = object.GetData(&format).unwrap();
                let memory = medium.u.hGlobal.0;
                let data = GlobalLock(memory);
                assert!(!data.is_null());
                let effect = data.cast::<u32>().read_unaligned();
                GlobalUnlock(memory);
                ReleaseStgMedium(&mut medium);
                effect
            };
            drop(object);
            unsafe { OleUninitialize() };
            assert_eq!(effect, DROPEFFECT_MOVE.0);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn hdrop_round_trips_without_touching_the_clipboard() {
        let paths = [r"\\?\C:\测试 目录\文件.txt", r"\\?\UNC\server\share\图.png"]
            .map(|s| shell_path(Path::new(s)).unwrap());
        let block = file_block(&paths).unwrap();
        assert_eq!(
            paths_from_drop(block.0).unwrap(),
            [
                PathBuf::from(r"C:\测试 目录\文件.txt"),
                PathBuf::from(r"\\server\share\图.png")
            ]
        );
    }

    #[test]
    fn rejects_invalid_names_and_mixed_parent_shell_moves_before_publication() {
        assert!(shell_path(Path::new("abc.txt")).is_err());
        assert!(shell_path(Path::new("C:\\x\0y")).is_err());
        assert!(shell_cut(&[r"C:\left\a".into(), r"C:\right\b".into()]).is_err());
    }
}
