use crate::{
    catalog::Selection,
    menu::{self, Change, Request},
    sheet::{Activity, Cell},
    sprite::{Frame, H, Mood, Pixels, W},
    surface::Surface,
};
use std::{
    fs, io,
    ptr::null_mut,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::w,
};

const ACTIVITY: u32 = WM_APP + 4;
const COMMAND: u32 = WM_APP + 1;
const REFLOW: u32 = WM_APP + 2;
const SELECTED: u32 = WM_APP + 3;
const POSE: &str = "mikan-position.txt";

struct Home {
    center: POINT,
    size: i32,
}

impl Home {
    fn load() -> Option<Self> {
        let meta = fs::symlink_metadata(POSE).ok()?;
        if !meta.is_file() || meta.len() > 64 {
            return None;
        }
        let data = fs::read_to_string(POSE).ok()?;
        let mut words = data.split_whitespace();
        let x = words.next()?.parse::<i32>().ok()?;
        let y = words.next()?.parse::<i32>().ok()?;
        let size = words.next()?.parse().ok()?;
        ((1..=3).contains(&size) && x.unsigned_abs() < 1_000_000 && y.unsigned_abs() < 1_000_000)
            .then_some(Self {
                center: POINT { x, y },
                size,
            })
    }

    fn save(&self) -> io::Result<()> {
        use io::Write;
        let tmp = format!("mikan-{}.tmp", std::process::id());
        let mut out = fs::File::create_new(&tmp)?;
        writeln!(out, "{} {} {}", self.center.x, self.center.y, self.size)?;
        drop(out);
        fs::rename(tmp, POSE)
    }

    fn fit(&mut self, reset: bool) -> io::Result<i32> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut other) = (96, 96);
        // SAFETY: only monitor geometry is read; pointers target live stack values.
        unsafe {
            let monitor = if reset {
                MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromPoint(self.center, MONITOR_DEFAULTTONEAREST)
            };
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                return Err(io::Error::last_os_error());
            }
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut other);
        }
        let scale = ((self.size * dpi as i32 + 48) / 96).clamp(1, 8);
        let r = info.rcWork;
        if reset {
            self.center = POINT {
                x: r.right - (W / 2 + 10) * scale,
                y: r.bottom - (H / 2 + 5) * scale,
            };
        }
        self.center.x = bound(self.center.x, r.left, r.right, W * scale / 2);
        self.center.y = bound(self.center.y, r.top, r.bottom, H * scale / 2);
        Ok(scale)
    }
}

fn bound(value: i32, lo: i32, hi: i32, half: i32) -> i32 {
    if hi - lo < half * 2 {
        lo + (hi - lo) / 2
    } else {
        value.clamp(lo + half, hi - half)
    }
}

struct Drag {
    start: POINT,
    anchor: POINT,
    moved: bool,
}

struct Pet {
    hwnd: HWND,
    surface: Surface,
    home: Home,
    drag: Option<Drag>,
    hidden: bool,
    mood: Mood,
    since: Instant,
    last: Option<Pixels>,
    skin: Selection,
    cell: Option<Cell>,
    activity: Activity,
    selection: Option<mpsc::Receiver<Option<Change>>>,
}

impl Pet {
    fn create(hwnd: HWND, saved: Option<Home>) -> io::Result<Self> {
        let reset = saved.is_none();
        let mut home = saved.unwrap_or(Home {
            center: POINT::default(),
            size: 2,
        });
        let surface = Surface::new(home.fit(reset)?)?;
        let mut pet = Self {
            hwnd,
            surface,
            home,
            drag: None,
            hidden: false,
            mood: Mood::Idle,
            since: Instant::now(),
            last: None,
            skin: Selection::default(),
            cell: None,
            activity: Activity::Idle,
            selection: None,
        };
        pet.show(false)?;
        Ok(pet)
    }

    fn pose(&mut self, mood: Mood) {
        self.mood = mood;
        self.since = Instant::now();
    }

    fn draw(&mut self) -> io::Result<()> {
        if self.hidden {
            return Ok(());
        }
        let elapsed = self.since.elapsed().as_millis();
        if (self.mood != Mood::Idle || self.activity == Activity::Idle)
            && let Some(next) = transition(self.mood, elapsed)
        {
            self.pose(next);
        }
        let elapsed = self.since.elapsed().as_millis();
        if let Some(sheet) = &self.skin.sheet {
            let cell = sheet.cell(self.mood, self.activity, elapsed);
            if self.cell != Some(cell) {
                let k = self.surface.scale;
                let pixels = sheet.render(cell, (W * k) as usize, (H * k) as usize);
                self.surface.show(self.hwnd, self.home.center, &pixels)?;
                self.cell = Some(cell);
            }
            return Ok(());
        }
        let tick = (self.since.elapsed().as_millis() / 110 % 304) as u32;
        let frame = Frame {
            mood: if self.mood == Mood::Idle {
                match self.activity {
                    Activity::Working => Mood::Eating,
                    Activity::Success => Mood::Happy,
                    Activity::Waiting | Activity::Error => Mood::Carried,
                    Activity::Idle => Mood::Idle,
                }
            } else {
                self.mood
            },
            tick,
        }
        .draw();
        if self.last.as_ref() != Some(&frame) {
            self.surface.show(self.hwnd, self.home.center, &frame)?;
            self.last = Some(frame);
        }
        Ok(())
    }

    fn place(&mut self, reset: bool) -> io::Result<()> {
        let scale = self.home.fit(reset)?;
        if self.surface.scale != scale {
            self.surface = Surface::new(scale)?;
        }
        self.last = None;
        self.cell = None;
        self.draw()
    }

    fn timer(&self) -> io::Result<()> {
        let ms = if self.drag.is_some() {
            16
        } else if self.skin.sheet.is_some() {
            65
        } else if self.mood == Mood::Asleep {
            400
        } else {
            110
        };
        // SAFETY: timer 1 belongs to this window and has no callback.
        unsafe {
            if self.hidden {
                KillTimer(self.hwnd, 1);
            } else if SetTimer(self.hwnd, 1, ms, None) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(())
    }

    fn request(&mut self, request: Request) -> io::Result<()> {
        if self.selection.is_some() {
            return Ok(());
        }
        let address = self.hwnd as usize;
        let key = self.skin.key.clone();
        let mut point = self.home.center;
        // SAFETY: capture pointer position before the directory scan starts.
        unsafe {
            GetCursorPos(&mut point);
        }
        let (send, recv) = mpsc::channel();
        thread::Builder::new()
            .name("pet-picker".into())
            .spawn(move || {
                let change = menu::run(request, &key, point);
                if send.send(change).is_ok() {
                    unsafe {
                        PostMessageW(address as HWND, SELECTED, 0, 0);
                    }
                }
            })?;
        self.selection = Some(recv);
        Ok(())
    }

    fn selected(&mut self) -> io::Result<()> {
        let Some(recv) = self.selection.as_ref() else {
            return Ok(());
        };
        let Ok(change) = recv.try_recv() else {
            return Ok(());
        };
        self.selection = None;
        match change {
            Some(Change::Select(s)) => {
                self.skin = s;
                self.pose(Mood::Idle);
                self.show(false)?;
            }
            Some(Change::Command(cmd)) => {
                self.command(cmd)?;
            }
            None => {}
        }
        Ok(())
    }

    fn activity(&mut self, state: Activity) -> io::Result<()> {
        if self.activity != state {
            self.activity = state;
            if self.drag.is_none() {
                self.pose(Mood::Idle);
                self.draw()?;
                self.timer()?;
            }
        }
        Ok(())
    }

    fn command(&mut self, action: &str) -> io::Result<&'static str> {
        if self.drag.is_some() {
            return Ok("请先松开宠物 / Finish dragging first");
        }
        if matches!(action, "manage" | "import") {
            if self.selection.is_some() {
                return Ok("请先完成当前操作 / Picker already open");
            }
            let request = if action == "import" {
                Request::Import
            } else {
                Request::Manage
            };
            self.request(request)?;
            return Ok("请选择宠物 / Choose a pet");
        }
        if action == "toggle" && !self.hidden {
            self.hidden = true;
            unsafe {
                ShowWindow(self.hwnd, SW_HIDE);
            }
            self.timer()?;
            return Ok("已隐藏，再点一次显示 / Hidden · click again to show");
        }
        let text = match action {
            "toggle" => "宠物已显示 / Pet is back",
            "nap" if self.mood == Mood::Asleep => {
                self.pose(Mood::Happy);
                "睡醒啦 / Good morning!"
            }
            "nap" => {
                self.pose(Mood::Asleep);
                "嘘，睡着了 / Sleep tight…"
            }
            "feed" => {
                self.pose(Mood::Eating);
                "小鱼收到啦 / Thanks for the fish!"
            }
            "pet" => {
                self.pose(Mood::Happy);
                "呼噜噜 / Purr…"
            }
            "size" => {
                self.home.size = self.home.size % 3 + 1;
                "已调整大小 / Resized"
            }
            "recall" => {
                self.pose(Mood::Happy);
                "宠物到啦 / Here I am!"
            }
            _ => return Ok("未知命令 / Unknown command"),
        };
        self.show(action == "recall")?;
        if matches!(action, "recall" | "size") && self.home.save().is_err() {
            return Ok("本次生效，位置保存失败 / Could not save layout");
        }
        Ok(text)
    }

    fn show(&mut self, reset: bool) -> io::Result<()> {
        self.hidden = false;
        self.place(reset)?;
        // SAFETY: SW_SHOWNOACTIVATE keeps keyboard focus in the terminal.
        unsafe {
            ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.timer()
    }

    fn press(&mut self, now: POINT) -> io::Result<()> {
        self.drag = Some(Drag {
            start: now,
            anchor: self.home.center,
            moved: false,
        });
        unsafe {
            SetCapture(self.hwnd);
        }
        self.timer()
    }

    fn motion(&mut self, now: POINT, released: bool) -> io::Result<()> {
        let Some(drag) = &mut self.drag else {
            return Ok(());
        };
        let (dx, dy) = (now.x - drag.start.x, now.y - drag.start.y);
        drag.moved |= dx.abs().max(dy.abs()) >= 4;
        let moved = drag.moved;
        if moved {
            self.home.center = POINT {
                x: drag.anchor.x + dx,
                y: drag.anchor.y + dy,
            };
            if self.mood != Mood::Carried {
                self.pose(Mood::Carried);
            }
            let k = self.surface.scale;
            // Keep the grab offset fixed until release, including across mixed-DPI displays.
            unsafe {
                SetWindowPos(
                    self.hwnd,
                    null_mut(),
                    self.home.center.x - W * k / 2,
                    self.home.center.y - H * k / 2,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER,
                );
            }
        }
        if released {
            self.drag = None;
            unsafe {
                ReleaseCapture();
            }
            self.pose(if moved { Mood::Idle } else { Mood::Happy });
            self.place(false)?;
            if moved {
                let _ = self.home.save();
            }
            self.timer()?;
        }
        self.draw()
    }
}

fn transition(mood: Mood, ms: u128) -> Option<Mood> {
    match mood {
        Mood::Idle if ms >= 60_000 => Some(Mood::Asleep),
        Mood::Eating if ms >= 1800 => Some(Mood::Happy),
        Mood::Happy if ms >= 1540 => Some(Mood::Idle),
        _ => None,
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: defer layout changes to the message loop; never re-enter Pet.
    unsafe {
        match msg {
            WM_MOUSEACTIVATE => MA_NOACTIVATE as isize,
            WM_DISPLAYCHANGE | WM_DPICHANGED | WM_SETTINGCHANGE => {
                PostMessageW(hwnd, REFLOW, 0, 0);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, w, l),
        }
    }
}

fn make_window() -> io::Result<HWND> {
    // SAFETY: static class name and procedure remain valid for the process lifetime.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: GetModuleHandleW(null_mut()),
            hCursor: LoadCursorW(null_mut(), IDC_HAND),
            lpszClassName: w!("CLI-Manager.Mikan"),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(io::Error::last_os_error());
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST,
            class.lpszClassName,
            w!("小橘 · Mikan"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            class.hInstance,
            null_mut(),
        );
        if hwnd.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(hwnd)
    }
}

pub fn run() -> io::Result<()> {
    let hwnd = make_window()?;
    let mut pet = Pet::create(hwnd, Home::load())?;
    if std::path::Path::new("current-pet.txt").exists() {
        pet.request(Request::Restore)?;
    }
    let (send, receive) = mpsc::channel();
    let (notify, activity) = mpsc::channel();
    let address = hwnd as usize;
    // Never block the GUI on stdin. Only integer messages cross the Win32 queue.
    thread::spawn(move || {
        let result = clim_plugin_sdk::serve_with_activity(
            "cli-manager.mikan",
            env!("CARGO_PKG_VERSION"),
            |cmd, _| {
                let (reply, wait) = mpsc::channel();
                if send.send((cmd.to_owned(), reply)).is_ok()
                    && unsafe { PostMessageW(address as HWND, COMMAND, 0, 0) } != 0
                    && let Ok(message) = wait.recv_timeout(Duration::from_secs(2))
                {
                    return message;
                }
                "窗口无响应 / Window unavailable".to_owned()
            },
            |state| {
                if notify.send(state).is_ok() {
                    unsafe {
                        PostMessageW(address as HWND, ACTIVITY, 0, 0);
                    }
                }
            },
        );
        let _ = result;
        unsafe {
            PostMessageW(address as HWND, WM_CLOSE, 0, 0);
        }
    });
    let mut msg = MSG::default();
    loop {
        // SAFETY: the window is owned by this thread and MSG lives throughout dispatch.
        match unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) } {
            -1 => return Err(io::Error::last_os_error()),
            0 => return Ok(()),
            _ => {}
        }
        match msg.message {
            COMMAND => {
                if let Ok((cmd, reply)) = receive.try_recv() {
                    let text = pet.command(&cmd)?;
                    let _ = reply.send(text.to_owned());
                }
            }
            ACTIVITY => {
                if let Ok(state) = activity.try_recv() {
                    pet.activity(state)?
                }
            }
            SELECTED => pet.selected()?,
            REFLOW if pet.drag.is_none() => pet.place(false)?,
            WM_LBUTTONDOWN => pet.press(msg.pt)?,
            WM_LBUTTONUP => pet.motion(msg.pt, true)?,
            WM_MOUSEMOVE if pet.drag.is_some() => pet.motion(msg.pt, false)?,
            WM_RBUTTONUP => {
                pet.command("manage")?;
            }
            WM_TIMER if pet.drag.is_some() => {
                let mut point = POINT::default();
                if unsafe { GetCursorPos(&mut point) } != 0 {
                    pet.motion(point, unsafe { GetAsyncKeyState(VK_LBUTTON as i32) } >= 0)?;
                }
            }
            WM_TIMER => {
                let previous = pet.mood;
                pet.draw()?;
                if previous != pet.mood {
                    pet.timer()?;
                }
            }
            _ => unsafe {
                DispatchMessageW(&msg);
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "opens a real non-activating window on a left-hand secondary display"]
    fn first_frame_is_visible_before_any_command() -> io::Result<()> {
        let hwnd = make_window()?;
        let center = POINT { x: -420, y: 420 };
        let mut pet = Pet::create(hwnd, Some(Home { center, size: 2 }))?;
        let mut bounds = RECT::default();
        // SAFETY: the test owns this window on the current thread.
        unsafe {
            assert_ne!(GetWindowRect(hwnd, &mut bounds), 0);
            assert!(bounds.right < 0 && bounds.right - bounds.left >= W);
            assert_ne!(GetForegroundWindow(), hwnd);
            assert_ne!(IsWindowVisible(hwnd), 0);
            pet.command("toggle")?;
            assert_eq!(IsWindowVisible(hwnd), 0);
            pet.command("toggle")?;
            assert_ne!(IsWindowVisible(hwnd), 0);
            DestroyWindow(hwnd);
        }
        Ok(())
    }

    #[test]
    fn feeding_ends_in_a_purr_then_rest() {
        assert_eq!(transition(Mood::Eating, 1799), None);
        assert_eq!(transition(Mood::Eating, 1800), Some(Mood::Happy));
        assert_eq!(transition(Mood::Happy, 1540), Some(Mood::Idle));
        assert_eq!(transition(Mood::Idle, 60_000), Some(Mood::Asleep));
        assert_eq!(transition(Mood::Asleep, 90_000), None);
        assert_eq!(transition(Mood::Carried, 90_000), None);
    }

    #[test]
    fn layout_respects_negative_origins_and_smaller_displays() {
        assert_eq!(bound(-750, -1920, 0, 64), -750);
        assert_eq!(bound(-3000, -1920, 0, 64), -1856);
        assert_eq!(bound(2600, -1920, 0, 64), -64);
        assert_eq!(bound(-600, 0, 80, 64), 40);
    }
}
