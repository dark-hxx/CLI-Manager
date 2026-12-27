//! Dialogs, directory enumeration and image decoding run off the animation and RPC threads.
use crate::catalog::{Catalog, Selection};
use anyhow::{Result, ensure};
use std::{
    ffi::OsString,
    os::windows::ffi::OsStringExt,
    path::PathBuf,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Security::TOKEN_QUERY,
        System::{Com::*, Threading::*},
        UI::{Controls::Dialogs::*, Shell::GetUserProfileDirectoryW, WindowsAndMessaging::*},
    },
    core::w,
};

pub enum Request {
    Restore,
    Manage,
    Import,
}
pub enum Change {
    Select(Selection),
    Command(&'static str),
}

// HOME/USERPROFILE are deliberately scoped to plugin storage by the host.
// Resolve only the OS profile for the two documented read-only pet collections.
fn profile() -> Option<PathBuf> {
    let mut token = null_mut();
    let mut buf = vec![0u16; 32768];
    let mut n = buf.len() as u32;
    // SAFETY: token is owned for this query, and n describes the writable buffer.
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let ok = GetUserProfileDirectoryW(token, buf.as_mut_ptr(), &mut n);
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
    }
    let end = buf.iter().position(|v| *v == 0)?;
    let path = PathBuf::from(OsString::from_wide(&buf[..end]));
    path.is_absolute().then_some(path)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn prompt(text: &str, flags: u32) -> bool {
    // SAFETY: both strings live throughout the modal call.
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(text).as_ptr(),
            w!("桌面宠物 · Mikan"),
            flags | MB_TOPMOST,
        ) == IDYES
    }
}

fn confirm(text: &str) -> bool {
    prompt(text, MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2)
}

fn pick() -> Result<Option<PathBuf>> {
    let mut buf = vec![0u16; 32768];
    let mut dialog = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        lpstrFilter: w!("Codex 宠物 / Codex pet\0*.zip;pet.json\0"),
        lpstrTitle: w!("导入 Codex 宠物 / Import Codex pet"),
        nFilterIndex: 1,
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_FILEMUSTEXIST
            | OFN_PATHMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT
            | OFN_NODEREFERENCELINKS,
        ..Default::default()
    };
    // SAFETY: the file buffer and filter remain alive for the synchronous dialog.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        ensure!(
            unsafe { CommDlgExtendedError() } == 0,
            "无法打开文件选择框 / File picker unavailable"
        );
        return Ok(None);
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    Ok(Some(OsString::from_wide(&buf[..end]).into()))
}

struct Popup {
    owner: HWND,
    menu: HMENU,
}

impl Drop for Popup {
    fn drop(&mut self) {
        // SAFETY: only this worker owns these two handles.
        unsafe {
            DestroyMenu(self.menu);
            DestroyWindow(self.owner);
        }
    }
}

impl Popup {
    fn new() -> Result<Self> {
        // A native, thread-local owner keeps TrackPopupMenu independent of the pet's loop.
        unsafe {
            let popup = Self {
                owner: CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
                    w!("STATIC"),
                    null(),
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                ),
                menu: CreatePopupMenu(),
            };
            ensure!(
                !popup.owner.is_null() && !popup.menu.is_null(),
                "菜单不可用 / Menu unavailable"
            );
            Ok(popup)
        }
    }
    fn add(&self, id: usize, label: &str, flags: u32) -> Result<()> {
        let label = wide(&label.replace('&', "&&"));
        // SAFETY: AppendMenuW copies the supplied text.
        ensure!(
            unsafe { AppendMenuW(self.menu, flags, id, label.as_ptr()) } != 0,
            "菜单不可用 / Menu unavailable"
        );
        Ok(())
    }
    fn choose(self, point: POINT) -> usize {
        // SAFETY: both handles belong to this thread; we request a command ID, not callbacks.
        unsafe {
            SetForegroundWindow(self.owner);
            TrackPopupMenu(
                self.menu,
                TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
                point.x,
                point.y,
                0,
                self.owner,
                null(),
            ) as usize
        }
    }
}

fn choose(
    catalog: &Catalog,
    current: &str,
    request: Request,
    point: POINT,
) -> Result<Option<Change>> {
    if matches!(request, Request::Restore) {
        return Ok(catalog.restore()?.map(Change::Select));
    }
    if matches!(request, Request::Manage) {
        let entries = catalog.scan();
        let popup = Popup::new()?;
        let checked = |key: &str| {
            if key == current {
                MF_CHECKED
            } else {
                MF_STRING
            }
        };
        popup.add(1, "导入 Codex 宠物… / Import ZIP or pet.json", MF_STRING)?;
        popup.add(0, "", MF_SEPARATOR)?;
        popup.add(2, "小橘 / Mikan", checked("mikan"))?;
        let mut source = None;
        for (i, e) in entries.iter().enumerate() {
            if source != Some(e.source) {
                source = Some(e.source);
                popup.add(0, e.source.label(), MF_GRAYED)?;
            }
            let name = e.name.chars().take(40).collect::<String>();
            popup.add(i + 10, &name, checked(&e.key))?;
        }
        popup.add(0, "", MF_SEPARATOR)?;
        popup.add(3, "打盹 / 叫醒 · Nap / Wake", MF_STRING)?;
        popup.add(4, "调整大小 / Resize", MF_STRING)?;
        popup.add(5, "摸摸 / Pet", MF_STRING)?;
        if current.starts_with("local:") {
            popup.add(6, "移除此宠物… / Remove this pet", MF_STRING)?;
        }
        match popup.choose(point) {
            1 => {}
            2 => return Ok(Some(Change::Select(Selection::default()))),
            3 => return Ok(Some(Change::Command("nap"))),
            4 => return Ok(Some(Change::Command("size"))),
            5 => return Ok(Some(Change::Command("pet"))),
            6 if confirm(
                "仅删除插件内的副本，保留原文件。继续？\nRemove the imported copy and switch to Mikan?",
            ) =>
            {
                catalog.remove(current)?;
                return Ok(Some(Change::Select(Selection::default())));
            }
            n if n >= 10 => {
                if let Some(e) = entries.get(n - 10) {
                    return Ok(Some(Change::Select(e.load()?)));
                }
            }
            _ => return Ok(None),
        }
    }
    let Some(path) = pick()? else { return Ok(None) };
    let selected = catalog.import(&path, || {
        confirm("本地已有同 ID 宠物。替换插件内的副本？\nReplace this local copy?")
    })?;
    Ok(selected.map(Change::Select))
}

pub fn run(request: Request, current: &str, point: POINT) -> Option<Change> {
    // SAFETY: initialize the dialog thread's apartment for its lifetime only.
    let com = unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0;
    let restore = matches!(request, Request::Restore);
    let catalog = Catalog::new(PathBuf::from("."), profile());
    let change = match choose(&catalog, current, request, point) {
        Ok(change) => change,
        Err(e) => {
            if !restore {
                prompt(&format!("{e:#}"), MB_OK | MB_ICONERROR);
            }
            None
        }
    };
    if !restore
        && let Some(Change::Select(ref s)) = change
        && catalog.save(&s.key).is_err()
    {
        prompt(
            "本次已切换，无法记住选择 / Could not save selection",
            MB_OK | MB_ICONWARNING,
        );
    }
    if com {
        unsafe { CoUninitialize() }
    }
    change
}
