mod hooks;
pub(super) use hooks::HookNumber;
pub(crate) use hooks::{HookEditor, HookModule, HookStatus, HookToast, Notifications};
#[cfg(windows)]
mod machine;
#[cfg(windows)]
mod rates;
use super::{Section, appearance::INFO_COUNT};
use crate::{
    model::Tool,
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{ClipboardItem, Div, Stateful, prelude::*, px, rgb};
use std::time::Duration;

#[derive(Clone, Copy)]
pub(crate) enum Event {
    Started,
    Failed,
    Exited(Option<i32>),
    SessionStart,
    Running,
    Failure,
    Interrupted,
    Waiting,
    Finished,
}
pub(super) struct Notice {
    when: String,
    tool: Tool,
    event: Event,
    external: bool,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct AppGpu {
    pub(super) busiest_percent: Option<f64>,
    pub(super) dedicated_bytes: Option<u64>,
    pub(super) shared_bytes: Option<u64>,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct Stats {
    pub(super) physical: Option<(u64, u64)>,
    pub(super) cpu: Option<u64>,
    pub(super) memory: Option<u32>,
    pub(super) app_mib: Option<usize>,
    pub(super) app_gpu: AppGpu,
    pub(super) gpu: Option<u64>,
    pub(super) vram: Option<u64>,
    pub(super) committed: Option<(u64, u64)>,
    pub(super) rates: [Option<u64>; 4],
}

pub(super) struct Machine {
    pub(super) host: String,
    pub(super) os: String,
    pub(super) ip: Option<String>,
    pub(super) processors: Option<(usize, u32)>,
    pub(super) uptime: u64,
    pub(super) disk: Option<(String, u64, u64)>,
}

#[derive(Default)]
struct Sample {
    counters: Option<(u64, u64)>,
    stats: Stats,
}
impl Sample {
    fn collect(previous: Option<(u64, u64)>) -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::{
                Foundation::FILETIME,
                System::{
                    ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
                    SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
                    Threading::{GetCurrentProcess, GetSystemTimes},
                },
            };
            let ticks =
                |t: FILETIME| u64::from(t.dwHighDateTime) << 32 | u64::from(t.dwLowDateTime);
            let mut idle = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            let mut memory = MEMORYSTATUSEX {
                dwLength: size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            let mut proc = PROCESS_MEMORY_COUNTERS::default();
            let mut out = Self::default();
            // Local output buffers, sized as required by Win32. GetCurrentProcess is a pseudo handle.
            unsafe {
                if GetSystemTimes(&mut idle, &mut kernel, &mut user) != 0 {
                    let (idle, total) = (ticks(idle), ticks(kernel) + ticks(user));
                    out.counters = Some((idle, total));
                    if let Some((before, start)) = previous
                        && start < total
                        && before <= idle
                    {
                        let elapsed = total - start;
                        out.stats.cpu = Some(elapsed.saturating_sub(idle - before) * 100 / elapsed);
                    }
                }
                if GlobalMemoryStatusEx(&mut memory) != 0 {
                    out.stats.memory = Some(memory.dwMemoryLoad);
                    out.stats.physical = Some((
                        memory.ullTotalPhys.saturating_sub(memory.ullAvailPhys),
                        memory.ullTotalPhys,
                    ));
                    let limit = memory.ullTotalPageFile;
                    if limit > 0 {
                        out.stats.committed = Some((
                            limit.saturating_sub(memory.ullAvailPageFile) / 1_048_576,
                            limit / 1_048_576,
                        ));
                    }
                }
                if GetProcessMemoryInfo(
                    GetCurrentProcess(),
                    &mut proc,
                    size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                ) != 0
                {
                    out.stats.app_mib = Some(proc.WorkingSetSize / 1_048_576);
                }
            }
            out
        }
        #[cfg(not(windows))]
        {
            let _ = previous;
            Self::default()
        }
    }
}

impl Workspace {
    pub(super) fn trim_memory(&mut self, cx: &mut Context<Self>) {
        if self.preferences.trimming {
            return;
        }
        self.preferences.trimming = true;
        self.show(
            self.t("正在优化应用内存…", "Trimming application memory…"),
            cx,
        );
        cx.spawn(async move |this, cx| {
            let (ok, before, after) = cx
                .background_executor()
                .spawn(async move {
                    let before = Sample::collect(None).stats.app_mib;
                    #[cfg(windows)]
                    // SAFETY: the pseudo handle always refers to this process. Never trim a PTY child.
                    let ok = unsafe {
                        windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet(
                            windows_sys::Win32::System::Threading::GetCurrentProcess(),
                        ) != 0
                    };
                    #[cfg(not(windows))]
                    let ok = false;
                    (ok, before, Sample::collect(None).stats.app_mib)
                })
                .await;
            let _ = this.update(cx, |ui, cx| {
                ui.preferences.trimming = false;
                ui.preferences.stats.app_mib = after;
                let message = match (ok, before, after) {
                    (true, Some(a), Some(b)) => format!(
                        "{} · {a} MB → {b} MB",
                        ui.t("已修剪应用工作集", "Working set trimmed")
                    ),
                    (true, _, _) => ui.t("已修剪应用工作集", "Working set trimmed").to_owned(),
                    _ => ui
                        .t("无法优化应用内存", "Could not trim application memory")
                        .to_owned(),
                };
                ui.show(message, cx);
            });
        })
        .detach();
    }
    fn needs_stats(&self) -> bool {
        match self.page {
            Page::Desk => {
                self.prefs.appearance.sidebar.cpu_cat
                    || self.is_stats_open()
                    || (self.prefs.appearance.info_enabled
                        && self
                            .prefs
                            .appearance
                            .info_items()
                            .any(super::status_bar::resource))
            }
            Page::Settings => matches!(self.section, Section::Developer),
            Page::History | Page::Sessions => false,
        }
    }
    pub(crate) fn refresh_stats(&self) {
        if let Some(sender) = &self.preferences.stats_refresh {
            let _ = sender.try_send(());
        }
    }

    pub(crate) async fn wait_for_sample(timer: impl Future, refresh: &async_channel::Receiver<()>) {
        let mut timer = std::pin::pin!(timer);
        let mut request = std::pin::pin!(refresh.recv());
        std::future::poll_fn(|context| {
            if timer.as_mut().poll(context).is_ready() || request.as_mut().poll(context).is_ready()
            {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
    }

    pub(crate) fn start_stats(&mut self, window: &gpui::Window, cx: &mut Context<Self>) {
        let (sender, refresh) = async_channel::bounded(1);
        self.preferences.stats_refresh = Some(sender);
        cx.spawn_in(window, async move |view, cx| {
            let mut previous = None;
            #[cfg(windows)]
            let mut query = None;
            #[cfg(windows)]
            let mut graphics = None;
            loop {
                let Ok((needed, show_rates, show_gpu, show_top, resources)) =
                    view.update_in(cx, |ui, window, _| {
                        let rates = ui
                            .prefs
                            .appearance
                            .info_items()
                            .any(|id| matches!(id, 11..=14));
                        (
                            window.is_visible() && ui.needs_stats(),
                            (ui.page == Page::Desk
                                && ui.resources_open()
                                && ui.prefs.appearance.sidebar.needs_rates())
                                || rates && ui.bar_height() > 0.,
                            (ui.page == Page::Desk
                                && ui.resources_open()
                                && ui.prefs.appearance.sidebar.needs_gpu())
                                || (ui.bar_height() > 0.
                                    && ui
                                        .prefs
                                        .appearance
                                        .info_items()
                                        .any(|id| matches!(id, 8 | 22 | 23))),
                            ui.resources_open() && ui.prefs.appearance.sidebar.needs_top(),
                            ui.resources_open(),
                        )
                    })
                else {
                    break;
                };
                let warmup = needed && previous.is_none();
                if needed {
                    #[cfg(windows)]
                    let sample = {
                        let (sample, next, gpu, top, machine) = cx
                            .background_executor()
                            .spawn(async move {
                                let mut sample = Sample::collect(previous);
                                let mut next = if show_rates {
                                    query.or_else(rates::Query::new)
                                } else {
                                    None
                                };
                                if let Some(q) = next.as_mut() {
                                    sample.stats.rates = q.sample();
                                }
                                let mut gpu = if show_gpu {
                                    graphics.or_else(rates::Query::graphics)
                                } else {
                                    None
                                };
                                if let Some(q) = gpu.as_mut() {
                                    q.sample_graphics(&mut sample.stats);
                                }
                                let top = if show_top {
                                    rates::top_memory()
                                } else {
                                    Vec::new()
                                };
                                (sample, next, gpu, top, resources.then(Machine::collect))
                            })
                            .await;
                        query = next;
                        graphics = gpu;
                        (sample, top, machine)
                    };
                    #[cfg(not(windows))]
                    let sample = cx
                        .background_executor()
                        .spawn(async move { Sample::collect(previous) })
                        .await;
                    #[cfg(not(windows))]
                    let sample = (sample, Vec::new(), None);
                    let (sample, top, machine) = sample;
                    previous = sample.counters;
                    if view
                        .update_in(cx, |ui, window, cx| {
                            if window.is_visible()
                                && ui.needs_stats()
                                && (ui.preferences.stats != sample.stats
                                    || ui.is_stats_open()
                                    || ui.preferences.top_memory != top)
                            {
                                if ui.resources_open() && resources {
                                    let samples = &mut ui.preferences.samples;
                                    if warmup {
                                        samples.clear();
                                    }
                                    if samples.len() >= 60 {
                                        samples.pop_front();
                                    }
                                    samples.push_back(sample.stats);
                                    ui.preferences.machine = machine;
                                } else {
                                    ui.preferences.samples.clear();
                                    ui.preferences.machine = None;
                                }
                                ui.preferences.sampled_at =
                                    jiff::Zoned::now().strftime("%H:%M:%S").to_string();
                                ui.preferences.stats = sample.stats;
                                ui.preferences.top_memory = top;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                } else {
                    previous = None;
                    #[cfg(windows)]
                    {
                        query = None;
                        graphics = None;
                    }
                }
                let delay = if warmup {
                    Duration::from_millis(450)
                } else {
                    Duration::from_secs(2)
                };
                Self::wait_for_sample(cx.background_executor().timer(delay), &refresh).await;
            }
        })
        .detach();
    }
    pub(crate) fn hook_event(&mut self, tool: Tool, event: Event, cx: &mut Context<Self>) {
        self.receive_notice(tool, event, false, cx);
    }
    pub(crate) fn receive_notice(
        &mut self,
        tool: Tool,
        event: Event,
        external: bool,
        cx: &mut Context<Self>,
    ) {
        let prefs = &self.prefs.appearance;
        let n = &prefs.notifications;
        if external && (!n.external || !n.enabled(tool)) {
            return;
        }
        let native = match event {
            Event::Started if !prefs.hooks[0] => return,
            Event::Failed if !prefs.hooks[1] => return,
            Event::Exited(_) if !prefs.hooks[2] => return,
            Event::Started | Event::Failed | Event::Exited(_) => None,
            Event::SessionStart => Some("SessionStart"),
            Event::Running => Some("UserPromptSubmit"),
            Event::Waiting if matches!(tool, Tool::Claude | Tool::Grok) => Some("Notification"),
            Event::Waiting => Some("PermissionRequest"),
            Event::Finished => Some("Stop"),
            Event::Failure => Some("StopFailure"),
            Event::Interrupted => None,
        };
        if let Some(name) = native {
            n.targets.dispatch(name, tool.command());
        }
        let alert = n.alerts(tool, event);
        let popup = !matches!(event, Event::SessionStart | Event::Running);
        let entry = Notice {
            when: jiff::Zoned::now().strftime("%H:%M:%S").to_string(),
            tool,
            event,
            external,
        };
        let msg = self.event_label(&entry);
        self.preferences.events.insert(0, entry);
        self.preferences.events.truncate(30);
        self.notify_hook(msg, alert, popup, cx);
    }
    pub(super) fn event_label(&self, entry: &Notice) -> String {
        let label = match entry.event {
            Event::SessionStart => self.t("会话启动", "Session started").to_owned(),
            Event::Running => self.t("运行中", "Running").to_owned(),
            Event::Interrupted => self.t("任务中断", "Task interrupted").to_owned(),
            Event::Failure => self.t("执行失败", "Task failed").to_owned(),
            Event::Waiting => self.t("等待确认", "Awaiting confirmation").to_owned(),
            Event::Finished => self.t("任务完成", "Task completed").to_owned(),
            Event::Started => self.t("终端已启动", "Terminal started").to_owned(),
            Event::Failed => self.t("无法启动终端", "Launch failed").to_owned(),
            Event::Exited(code) => format!(
                "{} · {}",
                self.t("进程退出", "Exited"),
                code.map_or_else(|| "—".into(), |c| c.to_string())
            ),
        };
        format!(
            "{}    {}{}    {label}",
            entry.when,
            if entry.external {
                self.t("外部 · ", "External · ")
            } else {
                ""
            },
            self.prefs.tool_label(entry.tool)
        )
    }

    pub(super) fn labels(&self) -> [&'static str; INFO_COUNT] {
        [
            self.t("终端工具", "Tool"),
            self.t("供应商", "Provider"),
            self.t("终端尺寸", "Grid"),
            self.t("字号", "Font"),
            self.t("运行中", "Running"),
            self.t("分支", "Branch"),
            "CPU",
            self.t("系统内存", "RAM"),
            self.t("应用内存", "App memory"),
            self.t("启动状态", "Process"),
            self.t("标签", "Tabs"),
            self.t("网络上行", "Upload"),
            self.t("网络下行", "Download"),
            self.t("磁盘读取", "Disk read"),
            self.t("磁盘写入", "Disk write"),
            self.t("今日 Token", "Today's tokens"),
            self.t("今日费用", "Today's cost"),
            "Claude Token",
            "Codex Token",
            self.t("运行中会话", "Running tasks"),
            self.t("等待确认", "Waiting for input"),
            self.t("当前终端 AI", "Active AI"),
            "GPU",
            self.t("显存", "Video memory"),
        ]
    }
    pub(super) fn info(&self, id: usize) -> String {
        let value = self.info_value(id);
        if matches!(id, 4 | 6..=8 | 10) {
            format!("{} {value}", self.labels()[id])
        } else {
            value
        }
    }

    pub(super) fn info_value(&self, id: usize) -> String {
        let stats = &self.preferences.stats;
        let tab = self
            .current()
            .and_then(|layout| layout.focus)
            .and_then(|id| self.tab(id));
        let session = tab.and_then(|t| t.session());
        let none = || "—".to_string();
        match id {
            0 => tab.map_or_else(none, |t| self.prefs.tool_label(t.tool).into()),
            1 => tab
                .and_then(|t| t.provider.as_deref())
                .unwrap_or("—")
                .to_string(),
            2 => session.map_or_else(none, |s| format!("{} × {}", s.size.cols, s.size.rows)),
            3 => format!("{} px", self.prefs.font_size),
            4 => self.tabs.iter().filter(|t| t.live()).count().to_string(),
            5 => self.branch.clone().unwrap_or_else(none),
            6 => stats.cpu.map_or_else(none, |v| format!("{v}%")),
            7 => stats.memory.map_or_else(none, |v| format!("{v}%")),
            8 => stats.app_mib.map_or_else(none, |v| format!("{v} MiB")),
            9 => tab.map_or_else(none, |t| {
                match &t.process {
                    crate::workspace::Process::Starting => self.t("启动中", "Starting"),
                    crate::workspace::Process::Failed(_) => self.t("启动失败", "Failed"),
                    _ if t.live() => self.t("运行中", "Running"),
                    _ => self.t("已退出", "Exited"),
                }
                .into()
            }),
            10 => self.tabs.len().to_string(),
            _ => String::new(),
        }
    }
    fn diagnostics(&self) -> String {
        format!(
            "CLI-Manager {} · {} / {} · GPUI / ConPTY\n{} · {} · {} · {}\n{} · {} · {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            self.info(6),
            self.info(7),
            self.info(8),
            self.info(4),
            if self.storage_error.is_some() {
                self.t("存储异常", "Storage error")
            } else {
                self.t("存储正常", "Storage OK")
            },
            self.prefs.appearance.mono_font(),
            self.info(3)
        )
    }
    pub(super) fn integration_body(
        &self,
        body: Stateful<Div>,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> (&'static str, Stateful<Div>) {
        match self.section {
            Section::Developer => {
                let diagnostics = self.diagnostics();
                (
                    self.t(
                        "仅本机诊断；复制内容不含路径、命令或会话正文。",
                        "Local diagnostics omit paths, commands and session text.",
                    ),
                    body.child(
                        self.option_row(self.t("运行环境", "Runtime"), p).child(
                            p.button("copy-diagnostics", self.t("复制诊断", "Copy diagnostics"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        ui.diagnostics(),
                                    ));
                                    ui.show(ui.t("已复制", "Copied"), cx);
                                })),
                        ),
                    )
                    .child(
                        text(diagnostics, 13., p.sub)
                            .line_height(px(24.))
                            .mb(px(18.)),
                    )
                    .child(self.switch(
                        "low-memory",
                        self.t(
                            "节省内存 · 新终端回滚上限固定为 1,000 行",
                            "Low memory · Limit new terminals to 1,000 scrollback lines",
                        ),
                        self.prefs.appearance.low_memory,
                        |a| &mut a.low_memory,
                        p,
                        cx,
                    )).child(self.local_process_events(p,cx)),
                )
            }
            Section::Hooks => (
                self.t(
                    "安装并管理 Claude Code、Codex、Kimi Code、Pi、Grok Build 和 Antigravity CLI 到 CLI-Manager 标签通知的桥接。",
                    "Manage notifications and CLI hook bridges.",
                ),
                body.pb(px(44.)).child(self.hook_settings(p, cx)),
            ),
            Section::Statusline => (
                self.t(
                    "可视化配置并安装 Claude Code、Codex 与 Antigravity CLI 状态栏。",
                    "Configure and install Claude Code, Codex and Antigravity CLI status lines.",
                ),
                body.child(self.statusline_settings((width - 72.).max(0.), p, cx)),
            ),
            _ => (
                self.t(
                    "在终端区域底部显示今日 Token、AI 会话与系统资源等实时信息，配色跟随终端主题。",
                    "Customize the terminal’s usage and system metrics.",
                ),
                body.track_scroll(&self.preferences.info_scroll)
                    .on_drag_move(cx.listener(Self::info_drag_scroll))
                    .child(self.info_settings((width - 72.).max(0.), p, cx)),
            ),
        }
    }
}

#[cfg(windows)]
#[test]
fn samples_memory_and_cpu_from_windows() {
    let first = Sample::collect(None);
    assert!(first.stats.app_mib.is_some_and(|m| m > 0));
    assert!(first.stats.memory.is_some_and(|m| m <= 100));
    std::thread::sleep(Duration::from_millis(120));
    let second = Sample::collect(first.counters);
    assert!(second.stats.cpu.is_some_and(|v| v <= 100));
}
