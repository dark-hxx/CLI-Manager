use super::*;
mod cards;
mod targets;
mod toast;
pub(crate) use cards::{HookModule, HookStatus};
pub(crate) use targets::{HookEditor, Targets};
pub(crate) use toast::HookToasts;

use gpui::FontWeight;
use serde::{Deserialize, Serialize};

const BELL: &str = "Bell";
const UP: &str = "ChevronUp";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Notifications {
    pub(crate) targets: Targets,
    pub(crate) primary_dirs: [Option<std::path::PathBuf>; 2],
    #[serde(deserialize_with = "read_hook_wsl")]
    pub(crate) hook_wsl: [Option<String>; 5],
    pub(crate) external: bool,
    // Old workspaces did not opt into Windows notifications.
    #[serde(default)]
    system: bool,
    session_start: bool,
    running: bool,
    attention: Option<bool>,
    failure: bool,
    pub(crate) waiting: bool,
    pub(crate) finished: bool,
    #[serde(deserialize_with = "read_extra_enabled")]
    pub(crate) extra: [bool; 5],
    #[serde(deserialize_with = "read_extra_open")]
    pub(crate) extra_open: [bool; 5],
    pub(crate) bridges: [bool; 2],
    pub(crate) bridge_open: [bool; 2],
    expanded: [bool; 3],
    toast: bool,
    auto_close: bool,
    seconds: u16,
    suppress_focused: bool,
    sound: bool,
    flash: bool,
    until_focus: bool,
    flashes: u16,
}

fn read_hook_wsl<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[Option<String>; 5], D::Error> {
    let mut items = Vec::<Option<String>>::deserialize(d)?;
    if !matches!(items.len(), 4 | 5) {
        return Err(serde::de::Error::custom("invalid hook_wsl length"));
    }
    items.resize(5, None);
    items
        .try_into()
        .map_err(|_| serde::de::Error::custom("invalid hook_wsl"))
}

fn read_extra_bools<'de, D: serde::Deserializer<'de>>(
    d: D,
    default_fifth: bool,
) -> Result<[bool; 5], D::Error> {
    let mut items = Vec::<bool>::deserialize(d)?;
    if !matches!(items.len(), 4 | 5) {
        return Err(serde::de::Error::custom("invalid extra hook flags"));
    }
    items.resize(5, default_fifth);
    items
        .try_into()
        .map_err(|_| serde::de::Error::custom("invalid extra hook flags"))
}

fn read_extra_enabled<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[bool; 5], D::Error> {
    read_extra_bools(d, true)
}

fn read_extra_open<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[bool; 5], D::Error> {
    read_extra_bools(d, false)
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            targets: Default::default(),
            primary_dirs: Default::default(),
            hook_wsl: Default::default(),
            external: false,
            system: true,
            session_start: false,
            running: false,
            attention: None,
            failure: true,
            waiting: true,
            finished: true,
            extra: [true, true, true, false, true],
            extra_open: [false; 5],
            bridges: [true; 2],
            bridge_open: [false; 2],
            expanded: [false; 3],
            toast: true,
            auto_close: true,
            seconds: 60,
            suppress_focused: true,
            sound: false,
            flash: true,
            until_focus: false,
            flashes: 5,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum HookNumber {
    Seconds,
    Flashes,
}

impl HookNumber {
    pub(crate) fn clamp(self, n: u16) -> u16 {
        match self {
            Self::Seconds => n.clamp(5, 3600),
            Self::Flashes => n.clamp(1, 20),
        }
    }
    pub(crate) fn value(self, prefs: &Notifications) -> u16 {
        match self {
            Self::Seconds => prefs.seconds,
            Self::Flashes => prefs.flashes,
        }
    }
    pub(crate) fn set(self, prefs: &mut Notifications, n: u16) {
        match self {
            Self::Seconds => prefs.seconds = self.clamp(n),
            Self::Flashes => prefs.flashes = self.clamp(n),
        }
    }
}

impl Notifications {
    pub(crate) fn import_preferences(&mut self, data: &serde_json::Value) {
        let events = &data["systemNotificationEvents"];
        let sections = &data["hookSettingsSectionsExpanded"];
        for (field, source) in [
            (&mut self.system, &data["systemNotificationsEnabled"]),
            (&mut self.toast, &data["hookPopupNotificationsEnabled"]),
            (&mut self.auto_close, &data["hookPopupAutoCloseEnabled"]),
            (
                &mut self.suppress_focused,
                &data["suppressSystemNotificationsWhenFocused"],
            ),
            (&mut self.flash, &data["taskbarAttentionEnabled"]),
            (&mut self.external, &data["hookAcceptExternalEvents"]),
            (&mut self.session_start, &events["SessionStart"]),
            (&mut self.running, &events["UserPromptSubmit"]),
            (&mut self.waiting, &events["PermissionRequest"]),
            (&mut self.finished, &events["Stop"]),
            (&mut self.failure, &events["StopFailure"]),
        ] {
            if let Some(value) = source.as_bool() {
                *field = value;
            }
        }
        if let Some(value) = events["Notification"].as_bool() {
            self.attention = Some(value);
        }
        if let Some(mode @ ("finite" | "untilFocused")) = data["taskbarAttentionMode"].as_str() {
            self.until_focus = mode == "untilFocused";
        }
        for (field, key) in [
            (HookNumber::Seconds, "hookPopupAutoCloseSeconds"),
            (HookNumber::Flashes, "taskbarAttentionFlashCount"),
        ] {
            if let Some(n) = data[key].as_u64().and_then(|n| u16::try_from(n).ok()) {
                field.set(self, n);
            }
        }
        for (field, key) in self.expanded.iter_mut().zip(["toast", "notifications"]) {
            if let Some(value) = sections[key].as_bool() {
                *field = value;
            }
        }
        for ((enabled, open), key) in self
            .bridges
            .iter_mut()
            .chain(&mut self.extra)
            .zip(self.bridge_open.iter_mut().chain(&mut self.extra_open))
            .zip(["claude", "codex", "kimi", "pi", "grok", "antigravity"])
        {
            if let Some(value) = data[format!("{key}HookBridgeEnabled")].as_bool() {
                *enabled = value;
            }
            if let Some(value) = sections[key].as_bool() {
                *open = value;
            }
        }
    }

    pub(crate) fn valid(&self) -> bool {
        self.targets.valid()
            && self.primary_dirs.iter().flatten().all(|p| {
                p.is_absolute() && !p.as_os_str().to_string_lossy().contains(char::is_control)
            })
            && self
                .hook_wsl
                .iter()
                .flatten()
                .all(|d| !d.is_empty() && d.len() <= 256 && !d.contains(char::is_control))
            && [HookNumber::Seconds, HookNumber::Flashes]
                .into_iter()
                .all(|key| key.value(self) == key.clamp(key.value(self)))
    }
    pub(crate) fn close_delay(&self) -> Option<Duration> {
        self.auto_close
            .then(|| Duration::from_secs(u64::from(self.seconds)))
    }
    fn effects(&self, focused: bool) -> (bool, bool) {
        (
            self.sound && !(self.suppress_focused && focused),
            self.flash && !focused,
        )
    }
}

#[cfg(windows)]
fn play_sound(path: Option<&std::path::Path>) -> bool {
    if let Some(path) = path {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Media::Audio::{
            PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT,
        };
        if !valid_wav(path) {
            return false;
        }
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: SND_FILENAME consumes this terminated path during the call, not an audio buffer.
        return unsafe {
            PlaySoundW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                SND_FILENAME | SND_ASYNC | SND_NODEFAULT,
            ) != 0
        };
    }
    use windows_sys::Win32::{
        System::Diagnostics::Debug::MessageBeep, UI::WindowsAndMessaging::MB_ICONINFORMATION,
    };
    // SAFETY: Windows queues the system sound; no user file or pointers are passed.
    unsafe { MessageBeep(MB_ICONINFORMATION) != 0 }
}

#[cfg(windows)]
fn system_notification(window: &gpui::Window, message: &str, silent: bool, cx: &mut gpui::App) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::sync::atomic::{AtomicU32, Ordering};
    use windows_sys::{
        Win32::{
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Shell::{
                    NIF_ICON, NIF_INFO, NIIF_NOSOUND, NIIF_USER, NIM_ADD, NIM_DELETE,
                    NOTIFYICONDATAW, Shell_NotifyIconW,
                },
                WindowsAndMessaging::LoadIconW,
            },
        },
        core::PCWSTR,
    };
    static NEXT: AtomicU32 = AtomicU32::new(1);
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return;
    };
    let hwnd = win.hwnd.get();
    let module = unsafe { GetModuleHandleW(std::ptr::null()) };
    if module.is_null() {
        return;
    }
    // winresource embeds the main executable icon as numeric RT_GROUP_ICON resource 1.
    let icon = unsafe { LoadIconW(module, 1usize as PCWSTR) };
    if icon.is_null() {
        return;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut data = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd as _,
        uID: id,
        uFlags: NIF_INFO | NIF_ICON,
        // SAFETY: the icon is loaded from this process's embedded executable resources.
        hIcon: icon,
        dwInfoFlags: NIIF_USER | if silent { NIIF_NOSOUND } else { 0 },
        ..Default::default()
    };
    for (to, from) in data
        .szInfoTitle
        .iter_mut()
        .zip("CLI-Manager".encode_utf16())
    {
        *to = from;
    }
    for (to, from) in data.szInfo.iter_mut().take(255).zip(message.encode_utf16()) {
        *to = from;
    }
    // SAFETY: these synchronous calls copy the notification data. No application
    // callback, shell command, or permanent registration is required.
    if unsafe { Shell_NotifyIconW(NIM_ADD, &data) } == 0 {
        return;
    }
    cx.spawn(async move |cx| {
        cx.background_executor()
            .timer(Duration::from_secs(15))
            .await;
        let data = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd as _,
            uID: id,
            ..Default::default()
        };
        // SAFETY: delete only the transient notification with this window and ID.
        unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data);
        }
    })
    .detach();
}

#[cfg(windows)]
fn flash(window: &gpui::Window, prefs: &Notifications) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx,
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(win) = handle.as_raw() else {
        return;
    };
    let data = FLASHWINFO {
        cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
        hwnd: win.hwnd.get() as _,
        dwFlags: if prefs.until_focus {
            FLASHW_TRAY | FLASHW_TIMERNOFG
        } else {
            FLASHW_TRAY
        },
        uCount: if prefs.until_focus {
            0
        } else {
            u32::from(prefs.flashes)
        },
        dwTimeout: 0,
    };
    // SAFETY: the window handle is borrowed on GPUI's UI thread for this synchronous call.
    unsafe {
        FlashWindowEx(&data);
    }
}

fn description(title: &str, subtitle: &str, p: Theme) -> Div {
    col()
        .min_w_0()
        .flex_1()
        .gap(px(4.))
        .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM))
        .when(!subtitle.is_empty(), |el| {
            el.child(text(subtitle, 12., p.muted).line_height(px(18.)))
        })
}

fn setting(title: &str, subtitle: &str, p: Theme) -> Div {
    row()
        .flex_none()
        .gap(px(14.))
        .py(px(12.))
        .child(description(title, subtitle, p))
}

#[cfg(target_os = "macos")]
fn valid_wav(path: &std::path::Path) -> bool {
    crate::platform::notifications::read_wav(path).is_some()
}

#[cfg(windows)]
fn valid_wav(path: &std::path::Path) -> bool {
    use std::io::Read;
    let mut header = [0; 12];
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
        && crate::local_fs::local_drive_metadata(path)
            .is_some_and(|m| m.is_file() && m.len() <= 8 * 1024 * 1024)
        && std::fs::File::open(path)
            .and_then(|mut f| f.read_exact(&mut header))
            .is_ok()
        && &header[..4] == b"RIFF"
        && &header[8..] == b"WAVE"
}

impl Workspace {
    #[cfg(any(windows, target_os = "macos"))]
    fn choose_wav(&mut self, cx: &mut Context<Self>) {
        if self.picking || !self.provider_writable(cx) {
            return;
        }
        self.picking = true;
        let picker = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(self.t("选择 WAV 文件", "Choose WAV file").into()),
        });
        cx.spawn(async move |this, cx| {
            let selection = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                _ => None,
            };
            let checked = if let Some(path) = selection {
                cx.background_executor()
                    .spawn(async move { Some((valid_wav(&path), path)) })
                    .await
            } else {
                None
            };
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                if let Some((valid, path)) = checked
                    && ui.provider_writable(cx)
                {
                    if !valid {
                        ui.show(
                            ui.t(
                                "请选择本机 WAV 文件（最多 8 MiB）",
                                "Select a local WAV file up to 8 MiB",
                            ),
                            cx,
                        );
                        return;
                    }
                    ui.prefs.appearance.hook_sound = Some(path);
                    ui.save();
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn notify_hook(&mut self, msg: String, alert: bool, cx: &mut Context<Self>) {
        let prefs = &self.prefs.appearance.notifications;
        #[cfg(any(windows, target_os = "macos"))]
        if alert
            && (prefs.system || prefs.sound || prefs.flash)
            && let Some(handle) = self.preferences.hook_window
        {
            let _ = handle.update(cx, |_, window, cx| {
                let (beep, attention) = prefs.effects(window.is_window_active());
                let system = prefs.system && !(prefs.suppress_focused && window.is_window_active());
                let wav = self.prefs.appearance.hook_sound.clone();
                #[cfg(windows)]
                {
                    if system {
                        system_notification(window, &msg, wav.is_some(), cx);
                    }
                    if (system && wav.is_some()) || (beep && !prefs.system) {
                        cx.background_spawn(async move {
                            if !play_sound(wav.as_deref()) {
                                play_sound(None);
                            }
                        })
                        .detach();
                    }
                    if attention {
                        flash(window, prefs);
                    }
                }
                #[cfg(target_os = "macos")]
                {
                    use crate::platform::notifications;
                    if system {
                        notifications::show(&msg, cx);
                    }
                    if system || beep {
                        cx.spawn(async move |cx| {
                            if !notifications::play(wav, cx).await {
                                notifications::play(None, cx).await;
                            }
                        })
                        .detach();
                    }
                    if attention {
                        notifications::attention(window, prefs.until_focus);
                    }
                }
            });
        }
        cx.notify();
    }

    pub(super) fn hook_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let prefs = &self.prefs.appearance.notifications;
        let groups = [
            (
                self.t("Hook 通知弹框", "Hook Toast Notifications"),
                self.t(
                    "控制各 CLI 的右下角弹框；终端标签小圆点不受弹框开关影响。",
                    "Manage bottom-right notifications without affecting terminal tab indicators.",
                ),
            ),
            (
                self.t("Hook 通知", "Hook Notifications"),
                self.t(
                    "管理外部终端 Hook 接收策略、系统通知、后台提醒和第三方通知渠道。",
                    "Manage external hooks, system notifications, background alerts and third-party delivery.",
                ),
            ),
        ];
        col()
            .flex_none()
            .gap(px(22.))
            .children(groups.into_iter().enumerate().map(|(idx, (title, hint))| {
                let open = prefs.expanded[idx];
                let toggle = row()
                    .py(px(2.))
                    .gap(px(12.))
                    .child(
                        text(title, 13., p.text)
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .group_hover("hook-section", move |style| {
                                style.text_color(rgb(p.accent))
                            }),
                    )
                    .child(icon(if open { UP } else { DOWN }, 16., p.muted));
                let header = col()
                    .id(("hook-section", idx))
                    .group("hook-section")
                    .cursor_pointer()
                    .px(px(16.))
                    .py(px(10.))
                    .gap(px(3.))
                    .child(toggle)
                    .child(text(hint, 12., p.muted).line_height(px(18.)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if !ui.provider_writable(cx) {
                            return;
                        }
                        if open {
                            ui.preferences.controls.blur();
                            ui.hook_editor.close();
                        }
                        ui.prefs.appearance.notifications.expanded[idx] = !open;
                        ui.save();
                        cx.notify();
                    }));
                col()
                    .flex_none()
                    .bg(rgb(p.panel))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(header)
                    .when(open, |el| {
                        let content = if idx == 0 {
                            self.popup_settings(p, cx)
                        } else {
                            self.hook_alert_settings(p, cx)
                        };
                        el.child(
                            col()
                                .px(px(16.))
                                .pt(px(4.))
                                .pb(px(8.))
                                .border_t_1()
                                .border_color(rgb(p.line))
                                .child(content),
                        )
                    })
            }))
            .child(self.agent_hook_options(p, cx))
    }

    fn popup_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let n = &self.prefs.appearance.notifications;
        let popup = setting(
            self.t("通知弹框", "Toast notifications"),
            self.t(
                "关闭后不再弹出 Hook 通知卡片，终端标签小圆点仍会更新。",
                "Enabled events are still logged when toasts are off.",
            ),
            p,
        )
        .child(self.preference_switch(
            "hook-toast",
            n.toast,
            p,
            move |ui, _| {
                ui.prefs.appearance.notifications.toast ^= true;
                ui.preferences.hook_toasts.clear();
            },
            cx,
        ));
        let auto = setting(
            self.t("自动关闭", "Auto-close"),
            self.t(
                "在指定时间后关闭通知弹框和已结束的子任务转录窗格。",
                "Close toasts and completed subtask panes after the specified delay.",
            ),
            p,
        )
        .child(self.preference_switch(
            "hook-auto",
            n.auto_close,
            p,
            move |ui, cx| {
                ui.prefs.appearance.notifications.auto_close ^= true;
                ui.reset_hook_timers(cx);
            },
            cx,
        ));
        let split = setting(
            self.t("子任务分屏", "Subtask split view"),
            self.t(
                "有新消息时自动打开子代理转录，不影响已有分屏。",
                "Open new transcripts without interrupting existing panes.",
            ),
            p,
        )
        .child(self.preference_switch(
            "hook-subagent-split",
            self.prefs.appearance.subagent_split,
            p,
            |ui, _| {
                let split = &mut ui.prefs.appearance.subagent_split;
                *split = !*split;
            },
            cx,
        ));
        let delay = setting(
            self.t("默认关闭时间", "Default close delay"),
            self.t("5–3,600 秒，默认 60 秒。", "5–3,600 seconds. Default: 60."),
            p,
        )
        .rounded_lg()
        .bg(rgb(p.bg))
        .px(px(12.))
        .child(self.hook_number(HookNumber::Seconds, n.auto_close, p, cx))
        .child(text(self.t("秒", "sec"), 12., p.sub));
        col()
            .pt(px(4.))
            .child(popup)
            .child(auto.border_t_1().border_color(rgb(p.line)))
            .child(split.border_t_1().border_color(rgb(p.line)))
            .child(delay)
    }

    pub(super) fn local_process_events(&self, p: Theme, cx: &Context<Self>) -> Div {
        let mut body = col().mt(px(18.)).child(
            text(self.t("本地进程事件", "Local process events"), 14., p.text)
                .font_weight(FontWeight::SEMIBOLD),
        );
        for (idx, label) in [
            self.t("终端启动", "Terminal started"),
            self.t("启动失败", "Launch failed"),
            self.t("进程自行退出", "Process exited"),
        ]
        .into_iter()
        .enumerate()
        {
            body = body.child(
                setting(label, "", p)
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(self.preference_switch(
                        ("hook-event", idx),
                        self.prefs.appearance.hooks[idx],
                        p,
                        move |ui, _| {
                            let active = &mut ui.prefs.appearance.hooks[idx];
                            *active = !*active;
                        },
                        cx,
                    )),
            );
        }
        body.child(self.hook_history(p, cx))
    }

    fn hook_alert_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let n = &self.prefs.appearance.notifications;
        let mut body=col().pt(px(4.))
            .child(setting(self.t("接收外部终端 Hook","Accept external hooks"),
                self.t("默认关闭。开启后也接收在其他终端或 IDE 中运行的 Claude、Codex、Kimi、Grok 事件。Pi、Antigravity 仅限绑定终端。","Off by default. Receive Claude, Codex, Kimi and Grok events from other terminals and IDEs. Pi and Antigravity require managed sessions."),p)
                .child(self.preference_switch("hook-external",n.external,p,|ui,cx|{
                    ui.prefs.appearance.notifications.external ^= true;
                    ui.sync_external_hooks(cx);
                },cx)));
        #[cfg(any(windows, target_os = "macos"))]
        {
            #[cfg(target_os = "macos")]
            let (help, attention, hint, finite) = (
                if crate::platform::notifications::bundled() {
                    self.t("通过卡片铃铛选择提醒事件。首次发送时请允许 macOS 通知。","Choose events with the bells on each card. Allow notifications when macOS asks.")
                } else {
                    self.t("仅 .app 支持系统通知。开发版仍可使用应用内弹框、声音与程序坞提醒。","System banners require an app bundle. In-app alerts, sounds and Dock attention remain available.")
                },
                self.t("程序坞提醒", "Dock attention"),
                self.t(
                    "仅在应用处于后台时跳动程序坞图标。",
                    "Bounce the Dock icon only while the app is in the background.",
                ),
                self.t("短暂提醒", "Brief"),
            );
            #[cfg(windows)]
            let (help, attention, hint, finite) = (
                self.t("每个 Hook 卡片下方可独立设置系统通知与任务栏提醒事件（灰色铃铛为关闭，蓝色铃铛为开启）。","Use the bell on each event card for system and taskbar alerts. Blue means enabled."),
                self.t("任务栏提醒", "Taskbar attention"),
                self.t("仅在窗口处于后台时闪烁任务栏图标。", "Flash the taskbar icon only while the window is in the background."),
                self.t("闪烁指定次数", "Finite"),
            );
            body=body.child(
                row().py(px(14.)).border_t_1().border_color(rgb(p.line)).gap(px(12.))
                .child(p.status(symbols::BELL,16.,if n.system{p.accent}else{p.muted}))
                .child(description(self.t("系统通知","System notifications"), help, p))
                .child(self.preference_switch("hook-system",n.system,p,|ui,_|{
                    let n=&mut ui.prefs.appearance.notifications;
                    n.system^=true;n.sound=false;
                },cx)))
                .child(
                    setting(attention, hint, p)
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(self.preference_switch(
                        "hook-flash",
                        n.flash,
                        p,
                        move |ui, _| ui.prefs.appearance.notifications.flash ^= true,
                        cx,
                    )),
                )
                .when(n.flash, |el| {
                    el.child(
                        setting(self.t("提醒方式", "Flash mode"), "", p).child(
                            p.segmented().children(
                                [
                                    finite,
                                    self.t("持续到窗口聚焦", "Until focused"),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(i, label)| {
                                    let selected = n.until_focus == (i == 1);
                                    p.segment(("flash-mode", i), label, selected)
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            if !selected && ui.provider_writable(cx) {
                                                ui.prefs.appearance.notifications.until_focus =
                                                    i == 1;
                                                ui.save();
                                                cx.notify();
                                            }
                                        }))
                                }),
                            ),
                        ),
                    )
                })
                .when(cfg!(windows) && n.flash && !n.until_focus, |el| {
                    el.child(
                        setting(
                            self.t("闪烁次数", "Flash count"),
                            self.t("1–20 次，默认 5 次。", "1–20 flashes. Default: 5."),
                            p,
                        )
                        .child(self.hook_number(
                            HookNumber::Flashes,
                            true,
                            p,
                            cx,
                        )),
                    )
                })
                .child(self.wav_settings(p,cx))
                .child(
                    setting(
                        self.t("窗口聚焦时不发送系统通知", "Suppress system notifications while focused"),
                        self.t(
                            "开启后，CLI-Manager 在前台时仅显示应用内通知，不发送系统通知或播放提示音。",
                            "Toasts and event history are unaffected.",
                        ),
                        p,
                    )
                    .child(self.preference_switch(
                        "hook-focus",
                        n.suppress_focused,
                        p,
                        move |ui, _| {
                            ui.prefs.appearance.notifications.suppress_focused ^= true
                        },
                        cx,
                    )),
                );
        }
        body.child(self.third_party_settings(p, cx))
    }

    #[cfg(any(windows, target_os = "macos"))]
    fn wav_settings(&self, p: Theme, cx: &Context<Self>) -> Div {
        let wav = self.prefs.appearance.hook_sound.as_ref();
        let filename = wav
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| self.t("未设置", "Not set"));
        col()
            .bg(rgb(p.bg))
            .rounded_lg()
            .gap(px(10.))
            .p(px(12.))
            .child(
                row()
                    .gap(px(10.))
                    .child(p.symbol(symbols::VOLUME, 15.))
                    .child(description(
                        self.t("自定义通知声音", "Custom notification sound"),
                        self.t(
                            "仅支持本机 WAV 文件，最多 8 MiB。",
                            "Local WAV files up to 8 MiB.",
                        ),
                        p,
                    ))
                    .child(
                        p.button("sound-file", self.t("选择声音", "Choose sound"))
                            .child(icon(FOLDER, 14., p.sub))
                            .on_click(cx.listener(|ui, _, _, cx| ui.choose_wav(cx))),
                    )
                    .when(wav.is_some(), |r| {
                        r.child(
                            p.icon_button("sound-reset", TRASH)
                                .tooltip(p.tip(self.t("恢复默认声音", "Reset sound")))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if ui.provider_writable(cx) {
                                        ui.prefs.appearance.hook_sound = None;
                                        ui.save();
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
            .child(
                row()
                    .gap(px(10.))
                    .child(text(filename, 12., p.sub).flex_1().min_w_0().truncate())
                    .child(
                        p.button("preview-sound", self.t("试听", "Preview"))
                            .child(icon(PLAY, 14., p.sub))
                            .when(wav.is_none(), |b| b.opacity(0.45))
                            .when(wav.is_some(), |b| {
                                b.on_click(cx.listener(|ui, _, _, cx| {
                                    #[cfg(target_os = "macos")]
                                    {
                                        let wav = ui.prefs.appearance.hook_sound.clone();
                                        cx.spawn(async move |this, cx| {
                                            if !crate::platform::notifications::play(wav, cx).await {
                                                let _ = this.update(cx, |ui, cx| {
                                                    ui.show(ui.t("无法播放，请重新选择 WAV 文件","Playback failed. Select another WAV file."), cx);
                                                });
                                            }
                                        }).detach();
                                    }
                                    #[cfg(windows)]
                                    if !play_sound(ui.prefs.appearance.hook_sound.as_deref()) {
                                        ui.show(
                                            ui.t(
                                                "无法播放，请重新选择 WAV 文件",
                                                "Playback failed. Select another WAV file.",
                                            ),
                                            cx,
                                        );
                                    }
                                }))
                            }),
                    ),
            )
            .child(text(
                if wav.is_none() {
                    self.t(
                        "未设置自定义声音，将使用系统默认声音。",
                        "The default notification sound will be used.",
                    )
                } else {
                    self.t(
                        "系统通知将使用所选声音，文件不可用时回退到默认声音。",
                        "System notifications use this file or the default if unavailable.",
                    )
                },
                12.,
                p.muted,
            ))
    }

    fn hook_history(&self, p: Theme, cx: &Context<Self>) -> Div {
        if self.preferences.events.is_empty() {
            return col().pt(px(12.)).child(text(
                self.t("暂无事件。", "No events yet."),
                13.,
                p.muted,
            ));
        }
        col()
            .pt(px(10.))
            .child(
                row().justify_end().child(
                    p.button("clear-events", self.t("清空", "Clear"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.preferences.events.clear();
                            cx.notify();
                        })),
                ),
            )
            .children(self.preferences.events.iter().map(|e| {
                text(self.event_label(e), 13., p.sub)
                    .line_height(px(28.))
                    .flex_none()
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn notification_defaults_bounds_and_focus() -> anyhow::Result<()> {
        let fresh = Notifications::default();
        assert!(fresh.system && fresh.flash && fresh.waiting && fresh.finished && !fresh.external);
        let mut n: Notifications =
            serde_json::from_str(r#"{"waiting":false,"finished":false,"flash":false}"#)?;
        assert!(!n.system && !n.external);
        assert!(!n.waiting && !n.finished);
        assert_eq!(n.close_delay(), Some(Duration::from_secs(60)));
        assert_eq!(n.effects(false), (false, false));
        n.flash = true;
        n.sound = true;
        assert_eq!(n.effects(true), (false, false));
        assert_eq!(n.effects(false), (true, true));
        n.suppress_focused = false;
        assert_eq!(n.effects(true), (true, false));
        n.auto_close = false;
        assert_eq!(n.close_delay(), None);
        n.seconds = 0;
        assert!(!n.valid());
        HookNumber::Seconds.set(&mut n, 4000);
        HookNumber::Flashes.set(&mut n, 0);
        assert!(n.valid());
        assert_eq!((n.seconds, n.flashes), (3600, 1));
        let legacy: Notifications = serde_json::from_str(
            r#"{"extra":[true,false,true,false],"extra_open":[false,true,false,false],"hook_wsl":[null,null,null,null]}"#,
        )?;
        assert_eq!(legacy.extra, [true, false, true, false, true]);
        assert_eq!(legacy.extra_open, [false, true, false, false, false]);
        assert_eq!(legacy.hook_wsl.len(), 5);
        Ok(())
    }
}
