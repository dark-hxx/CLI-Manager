//! Explorer only forwards directories. A normal second launch remains read-only.
use super::{Confirm, Open, Workspace};
use crate::model;
use gpui::{AppContext, Context, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    ffi::OsString,
    hash::{DefaultHasher, Hash, Hasher},
    os::windows::ffi::OsStringExt,
    path::{Component, Path, PathBuf, Prefix},
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::{CloseHandle, HWND},
        System::{
            DataExchange::COPYDATASTRUCT,
            Threading::{
                OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
            },
        },
        UI::{
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    w,
};

const MARK: *const u16 = w!("CLI-Manager.Explorer.Writer.1");
// Read the previous marker so an upgraded CLI-Manager can still forward Explorer requests to an older window.
const LEGACY_MARK: *const u16 = w!("FarDock.Explorer.Writer.1");
const MAX_BYTES: usize = 128 * 1024;
const WM_MAINTENANCE_CLOSE: u32 = WM_APP + 0x4d;

fn directory(path: &Path) -> Option<PathBuf> {
    // Accept a drive-rooted directory only, never a command line, device or UNC path.
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_)) || !path.is_absolute() {
        return None;
    }
    let text = path.to_str()?;
    if text.len() > MAX_BYTES || text.contains(['"', '\0']) || text[2..].contains(':') {
        return None;
    }
    model::project_path(path).ok()
}

fn warn(message: *const u16) {
    // SAFETY: callers provide static, NUL-terminated strings.
    unsafe { MessageBoxW(null_mut(), message, w!("CLI-Manager"), MB_ICONWARNING) };
}

pub(crate) fn request(mut args: impl Iterator<Item = OsString>) -> Option<Open> {
    let dir = args.next().filter(|_| args.next().is_none());
    let Some(dir) = dir.and_then(|arg| directory(Path::new(&arg))) else {
        warn(w!("请选择有效的本地目录。\nSelect a valid local folder."));
        return None;
    };
    let file = model::config_file().ok()?;
    // Reserve the same lock the writer will own, including during GPUI startup.
    // A second simultaneous click can then wait for its window to become ready.
    let deadline = Instant::now() + Duration::from_secs(4);
    loop {
        if let Ok(lock) = model::claim_writer(&file) {
            return Some(Open::Explorer(dir, lock));
        }
        if let Some(key) = scope()
            && let Some(hwnd) = find_writer(key)
        {
            if send(hwnd, key, &dir) {
                return None;
            }
            // A timeout does not prove that the receiver didn't enqueue the request.
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    warn(w!(
        "无法联系此工作区的可写窗口，请检查窗口状态后重试。\nCannot reach the writable CLI-Manager window. Check the workspace and retry."
    ));
    None
}

fn scope() -> Option<usize> {
    let mut key = DefaultHasher::new();
    for path in [std::env::current_exe().ok()?, model::data_dir().ok()?] {
        path.canonicalize().ok()?.hash(&mut key);
    }
    Some((key.finish() as usize).max(1))
}

fn find_writer(key: usize) -> Option<HWND> {
    struct Search {
        key: usize,
        hwnd: HWND,
    }
    unsafe extern "system" fn check(hwnd: HWND, data: isize) -> i32 {
        // SAFETY: EnumWindows invokes this synchronously with the stack-local Search.
        let search = unsafe { &mut *(data as *mut Search) };
        if unsafe { GetPropW(hwnd, MARK) } as usize == search.key
            || unsafe { GetPropW(hwnd, LEGACY_MARK) } as usize == search.key
        {
            search.hwnd = hwnd;
            return 0;
        }
        1
    }
    let mut search = Search {
        key,
        hwnd: null_mut(),
    };
    unsafe { EnumWindows(Some(check), (&mut search as *mut Search) as isize) };
    (!search.hwnd.is_null()).then_some(search.hwnd)
}

fn same_installation(hwnd: HWND) -> Option<u32> {
    let mut pid = 0;
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    // SAFETY: all output pointers refer to live buffers. Close our process handle once.
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
    }
    let image = PathBuf::from(OsString::from_wide(&buf[..len as usize]));
    (image.canonicalize().ok()? == std::env::current_exe().ok()?.canonicalize().ok()?)
        .then_some(pid)
}

fn send(hwnd: HWND, key: usize, path: &Path) -> bool {
    let (Some(pid), Some(text)) = (same_installation(hwnd), path.to_str()) else {
        return false;
    };
    let data = COPYDATASTRUCT {
        dwData: key,
        cbData: text.len() as u32,
        lpData: text.as_ptr().cast_mut().cast(),
    };
    let mut accepted = 0;
    // SAFETY: WM_COPYDATA marshals a copy; both buffers live throughout this call.
    unsafe {
        if pid != std::process::id() {
            AllowSetForegroundWindow(pid);
        }
        SendMessageTimeoutW(
            hwnd,
            WM_COPYDATA,
            0,
            (&data as *const COPYDATASTRUCT) as isize,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            3000,
            &mut accepted,
        ) != 0
            && accepted == 1
    }
}

type Sender = async_channel::Sender<PathBuf>;

struct WindowContext {
    sender: Sender,
    maintenance_exit: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    wparam: usize,
    lparam: isize,
    key: usize,
    context: usize,
) -> isize {
    if msg == WM_MAINTENANCE_CLOSE {
        let window_context = unsafe { &*(context as *const WindowContext) };
        if same_installation(hwnd) == Some(std::process::id()) {
            window_context
                .maintenance_exit
                .store(true, std::sync::atomic::Ordering::Release);
        }
        return 1;
    }
    if msg == WM_COPYDATA && lparam != 0 {
        // SAFETY: Windows supplies the marshalled buffer only for this synchronous
        // callback. Copy it before returning and defer file I/O to a background task.
        let data = unsafe { &*(lparam as *const COPYDATASTRUCT) };
        if data.dwData == key {
            let len = data.cbData as usize;
            if data.lpData.is_null() || !(1..=MAX_BYTES).contains(&len) {
                return 0;
            }
            let bytes = unsafe { std::slice::from_raw_parts(data.lpData.cast::<u8>(), len) };
            let sender = unsafe { &*(context as *const WindowContext) };
            return std::str::from_utf8(bytes)
                .is_ok_and(|text| sender.sender.try_send(PathBuf::from(text)).is_ok())
                as isize;
        }
    } else if msg == WM_NCDESTROY {
        // SAFETY: attach transferred one Box to this window subclass.
        unsafe {
            RemovePropW(hwnd, MARK);
            RemoveWindowSubclass(hwnd, Some(receive), key);
            drop(Box::from_raw(context as *mut WindowContext));
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

fn attach(
    hwnd: HWND,
    key: usize,
    sender: Sender,
    maintenance_exit: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> bool {
    let context = Box::into_raw(Box::new(WindowContext {
        sender,
        maintenance_exit,
    }));
    // SAFETY: invoked once on the window thread, released at WM_NCDESTROY.
    unsafe {
        if SetWindowSubclass(hwnd, Some(receive), key, context as usize) == 0 {
            drop(Box::from_raw(context));
            return false;
        }
        SetPropW(hwnd, MARK, key as _) != 0
    }
}

pub(super) fn listen(
    first: Option<PathBuf>,
    maintenance_exit: std::sync::Arc<std::sync::atomic::AtomicBool>,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let (tx, rx) = async_channel::bounded(32);
    let mut cold = first.is_some();
    if let Some(dir) = first {
        let _ = tx.try_send(dir);
    }
    if let Ok(handle) = HasWindowHandle::window_handle(window)
        && let RawWindowHandle::Win32(native) = handle.as_raw()
        && let Some(key) = scope()
    {
        attach(native.hwnd.get() as HWND, key, tx, maintenance_exit);
    }
    cx.spawn_in(window, async move |this, cx| {
        while let Ok(path) = rx.recv().await {
            let dir = cx.background_spawn(async move { directory(&path) }).await;
            let mut activate = !cold;
            cold = false;
            loop {
                let pending = this.update_in(cx, |ui, window, cx| {
                    if activate {
                        activate = false;
                        if let Ok(handle) = HasWindowHandle::window_handle(window)
                            && let RawWindowHandle::Win32(native) = handle.as_raw()
                        {
                            let hwnd = native.hwnd.get() as HWND;
                            // Our sender grants foreground rights. Do not synthesize key events.
                            unsafe {
                                if IsIconic(hwnd) != 0 {
                                    ShowWindowAsync(hwnd, SW_RESTORE);
                                }
                                SetForegroundWindow(hwnd);
                            }
                        }
                    }
                    if matches!(ui.confirm, Some(Confirm::Reopen)) {
                        return true;
                    }
                    if let Some(dir) = &dir {
                        ui.open_explorer_shell(dir.clone(), cx);
                    } else {
                        ui.show(ui.t("目录不可用", "Folder unavailable"), cx);
                    }
                    false
                });
                match pending {
                    Ok(false) => break,
                    Err(_) => return,
                    Ok(true) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(200))
                            .await
                    }
                }
            }
        }
    })
    .detach();
}

impl Workspace {
    fn open_explorer_shell(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        if self.editor.is_some()
            || self.confirm.is_some()
            || self.restoring
            || self.picking
            || self.tree_edit.is_some()
            || self.history_writing()
            || self.files.has_unsaved(None)
            || !self.workspace_writable()
            || !self.can_leave_provider_editor(cx)
        {
            self.show(
                self.t(
                    "请完成当前操作后重新从资源管理器打开目录",
                    "Finish the current operation and retry from Explorer",
                ),
                cx,
            );
            return;
        }
        let id = self.prefs.select(dir);
        self.choose(id, cx);
        // Never dispatch the matching project's CLI, SSH or startup command.
        self.new_shell(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_directory_accepts_local_root_and_spaces_only_as_paths() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("项目 1 & 2");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(directory(&folder.join(".")).unwrap(), folder);
        let drive = root.path().ancestors().last().unwrap();
        assert_eq!(directory(&drive.join(".")).unwrap(), drive);
        for invalid in [".", "C:folder", r"\\.\C:\", r"\\server\share", "--other"] {
            assert!(directory(Path::new(invalid)).is_none());
        }
        let file = folder.join("file.txt");
        std::fs::write(&file, []).unwrap();
        assert!(directory(&file).is_none());
    }

    #[test]
    fn explorer_forwards_only_to_the_scoped_writer_and_releases_on_close() {
        let (tx, rx) = async_channel::bounded(1);
        let key = usize::from_le_bytes(
            uuid::Uuid::new_v4().as_bytes()[..size_of::<usize>()]
                .try_into()
                .unwrap(),
        );
        // A hidden test-only native window, not a GPUI instance or a user workspace.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1,
                1,
                null_mut(),
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null());
        let maintenance_exit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        assert!(attach(
            hwnd,
            key,
            tx,
            std::sync::Arc::clone(&maintenance_exit),
        ));
        assert_eq!(find_writer(key), Some(hwnd));
        assert_eq!(unsafe { SendMessageW(hwnd, WM_MAINTENANCE_CLOSE, 0, 0) }, 1);
        assert!(maintenance_exit.load(std::sync::atomic::Ordering::Acquire));
        assert!(find_writer(key ^ 1).is_none());
        let dir = Path::new(r"D:\目录 with spaces");
        assert!(!send(hwnd, key ^ 1, dir));
        assert!(send(hwnd, key, dir));
        assert!(!send(hwnd, key, dir));
        assert_eq!(rx.try_recv().unwrap(), dir);
        unsafe { DestroyWindow(hwnd) };
        assert!(rx.is_closed());
        assert!(find_writer(key).is_none());
    }
}
