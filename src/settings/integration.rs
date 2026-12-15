#[cfg(windows)]
mod rates;
use super::{
    Section,
    appearance::{INFO_COUNT, List},
};
use crate::{
    model::{Panel, Tool},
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
}
pub(super) struct Notice {
    when: String,
    tool: Tool,
    event: Event,
}

#[derive(Default, Clone, Copy, PartialEq)]
pub(super) struct Stats {
    pub(super) cpu: Option<u64>,
    pub(super) memory: Option<u32>,
    pub(super) app_mib: Option<usize>,
    pub(super) rates: [Option<u64>; 4],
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
    fn needs_stats(&self) -> bool {
        match self.page {
            Page::Desk => {
                self.prefs.panel == Some(Panel::Stats)
                    || (self.prefs.appearance.info_enabled
                        && self
                            .prefs
                            .appearance
                            .info_items()
                            .any(super::status_bar::resource))
            }
            Page::Settings => matches!(self.section, Section::Developer | Section::InfoBar),
            Page::History => false,
        }
    }
    pub(crate) fn start_stats(&self, window: &gpui::Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |view, cx| {
            let mut previous = None;
            #[cfg(windows)]
            let mut query = None;
            loop {
                let Ok((needed, show_rates)) = view.update_in(cx, |ui, window, _| {
                    let rates = ui
                        .prefs
                        .appearance
                        .info_items()
                        .any(|id| matches!(id, 11..=14));
                    (
                        window.is_visible() && ui.needs_stats(),
                        rates
                            && (ui.bar_height() > 0.
                                || ui.section == Section::InfoBar && ui.page == Page::Settings),
                    )
                }) else {
                    break;
                };
                let warmup = needed && previous.is_none();
                if needed {
                    #[cfg(windows)]
                    let sample = {
                        let (sample, next) = cx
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
                                (sample, next)
                            })
                            .await;
                        query = next;
                        sample
                    };
                    #[cfg(not(windows))]
                    let sample = cx
                        .background_executor()
                        .spawn(async move { Sample::collect(previous) })
                        .await;
                    previous = sample.counters;
                    if view
                        .update_in(cx, |ui, window, cx| {
                            if window.is_visible()
                                && ui.needs_stats()
                                && ui.preferences.stats != sample.stats
                            {
                                ui.preferences.stats = sample.stats;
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
                    }
                }
                let delay = if warmup {
                    Duration::from_millis(450)
                } else {
                    Duration::from_secs(2)
                };
                cx.background_executor().timer(delay).await;
            }
        })
        .detach();
    }
    pub(crate) fn hook_event(&mut self, tool: Tool, event: Event, cx: &mut Context<Self>) {
        let idx = match event {
            Event::Started => 0,
            Event::Failed => 1,
            Event::Exited(_) => 2,
        };
        if !self.prefs.appearance.hooks[idx] {
            return;
        }
        let entry = Notice {
            when: jiff::Zoned::now().strftime("%H:%M:%S").to_string(),
            tool,
            event,
        };
        let msg = self.event_label(&entry);
        self.preferences.events.insert(0, entry);
        self.preferences.events.truncate(30);
        self.show(msg, cx);
    }
    fn event_label(&self, entry: &Notice) -> String {
        let label = match entry.event {
            Event::Started => self.t("终端已启动", "Terminal started").to_owned(),
            Event::Failed => self.t("无法启动终端", "Launch failed").to_owned(),
            Event::Exited(code) => format!(
                "{} · {}",
                self.t("进程退出", "Exited"),
                code.map_or_else(|| "—".into(), |c| c.to_string())
            ),
        };
        format!(
            "{}    {}    {label}",
            entry.when,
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
            "FarDock",
            self.t("启动状态", "Process"),
            self.t("标签", "Tabs"),
            self.t("网络上行", "Upload"),
            self.t("网络下行", "Download"),
            self.t("磁盘读取", "Disk read"),
            self.t("磁盘写入", "Disk write"),
            self.t("今日 Token", "Today's tokens"),
        ]
    }
    pub(super) fn info(&self, id: usize) -> String {
        let stats = &self.preferences.stats;
        let tab = self
            .current()
            .and_then(|layout| layout.focus)
            .and_then(|id| self.tab(id));
        let session = tab.and_then(|t| t.session());
        let none = || "—".to_string();
        let value = match id {
            0 => return tab.map_or_else(none, |t| self.prefs.tool_label(t.tool).into()),
            1 => {
                return tab
                    .and_then(|t| t.provider.as_deref())
                    .unwrap_or("—")
                    .to_string();
            }
            2 => {
                return session.map_or_else(none, |s| format!("{} × {}", s.size.cols, s.size.rows));
            }
            3 => return format!("{} px", self.prefs.font_size),
            4 => self.tabs.iter().filter(|t| t.live()).count().to_string(),
            5 => return self.branch.clone().unwrap_or_else(none),
            6 => stats.cpu.map_or_else(none, |v| format!("{v}%")),
            7 => stats.memory.map_or_else(none, |v| format!("{v}%")),
            8 => stats.app_mib.map_or_else(none, |v| format!("{v} MiB")),
            9 => {
                return tab.map_or_else(none, |t| {
                    match &t.process {
                        crate::workspace::Process::Starting => self.t("启动中", "Starting"),
                        crate::workspace::Process::Failed(_) => self.t("启动失败", "Failed"),
                        _ if t.live() => self.t("运行中", "Running"),
                        _ => self.t("已退出", "Exited"),
                    }
                    .into()
                });
            }
            10 => self.tabs.len().to_string(),
            _ => return String::new(),
        };
        format!("{} {value}", self.labels()[id])
    }
    pub(crate) fn stats_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        col().flex_1().min_h_0().child(
            col()
                .id("stats-scroll")
                .overflow_y_scroll()
                .p(px(14.))
                .gap(px(10.))
                .child(text(self.t("实时统计", "Live stats"), 16., p.text))
                .child(text(
                    self.t(
                        "系统与本应用 · 每 2 秒采样",
                        "System and app · sampled every 2s",
                    ),
                    12.,
                    p.muted,
                ))
                .child(
                    p.button(
                        "stats-usage",
                        self.t("查看会话用量与费用", "Session usage and costs"),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.open_sessions(ui.project_id(), cx);
                        ui.show_session_usage(true, cx);
                    })),
                )
                .children([6, 7, 8, 4, 10].into_iter().map(|i| {
                    let s = self.preferences.stats;
                    let percent = match i {
                        6 => s.cpu,
                        7 => s.memory.map(u64::from),
                        _ => None,
                    };
                    col()
                        .p(px(13.))
                        .gap(px(8.))
                        .rounded_lg()
                        .bg(rgb(p.panel))
                        .child(text(self.info(i), 14., p.text))
                        .when_some(percent, |el, v| {
                            el.child(
                                row().h(px(5.)).rounded_full().bg(rgb(p.line)).child(
                                    row()
                                        .h_full()
                                        .rounded_full()
                                        .w(gpui::relative(v as f32 / 100.))
                                        .bg(rgb(if i == 6 { p.green } else { p.blue })),
                                ),
                            )
                        })
                }))
                .children(self.tabs.iter().map(|t| {
                    let id = t.id;
                    let project = t.project;
                    row()
                        .id(("stats-session", id))
                        .cursor_pointer()
                        .gap(px(9.))
                        .px(px(8.))
                        .h(px(32.))
                        .rounded_md()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(crate::editor::tool_icon(t.tool, p))
                        .child(
                            text(
                                format!(
                                    "{} · {}",
                                    self.prefs.project(project).map_or("—", |p| p.name.as_str()),
                                    self.prefs.tool_label(t.tool)
                                ),
                                12.,
                                p.text,
                            )
                            .truncate()
                            .min_w_0()
                            .flex_1(),
                        )
                        .child(text(
                            if t.live() { "●" } else { "○" },
                            14.,
                            if t.live() { p.green } else { p.muted },
                        ))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.choose(project, cx);
                            ui.focus_tab(id, cx);
                        }))
                })),
        )
    }
    fn diagnostics(&self) -> String {
        format!(
            "FarDock {} · {} / {} · GPUI / ConPTY\n{} · {} · {} · {}\n{} · {} · {}",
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
                    )),
                )
            }
            Section::Hooks => (
                self.t(
                    "本地进程通知仅保留最近 30 条，退出即清空。子代理 Hook 需单独确认。",
                    "Last 30 process events in memory. Subagent hooks require separate confirmation.",
                ),
                body.child(self.switch(
                    "hook-start",
                    self.t("终端启动", "Terminal started"),
                    self.prefs.appearance.hooks[0],
                    |a| &mut a.hooks[0],
                    p,
                    cx,
                ))
                .child(self.switch(
                    "hook-fail",
                    self.t("启动失败", "Launch failed"),
                    self.prefs.appearance.hooks[1],
                    |a| &mut a.hooks[1],
                    p,
                    cx,
                ))
                .child(self.switch(
                    "hook-exit",
                    self.t("进程自行退出", "Process exited"),
                    self.prefs.appearance.hooks[2],
                    |a| &mut a.hooks[2],
                    p,
                    cx,
                ))
                .child(self.switch(
                    "hook-subagent-split",
                    self.t("子代理有消息时自动分屏", "Auto-split on subagent activity"),
                    self.prefs.appearance.subagent_split,
                    |a| &mut a.subagent_split,
                    p,
                    cx,
                ))
                .child(self.agent_hook_options(p, cx))
                .child(
                    row()
                        .mt(px(18.))
                        .mb(px(10.))
                        .gap(px(10.))
                        .child(text(self.t("事件记录", "Events"), 14., p.text).flex_1())
                        .child(
                            p.button("test-hook", self.t("测试通知", "Test notification"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.show(
                                        ui.t(
                                            "测试 · 本地通知正常",
                                            "Test · local notification ready",
                                        ),
                                        cx,
                                    )
                                })),
                        )
                        .child(p.button("clear-events", self.t("清空", "Clear")).on_click(
                            cx.listener(|ui, _, _, cx| {
                                ui.preferences.events.clear();
                                cx.notify();
                            }),
                        )),
                )
                .when(self.preferences.events.is_empty(), |el| {
                    el.child(text(
                        self.t(
                            "暂无事件。启用后请启动一个终端。",
                            "No events. Enable and launch a terminal.",
                        ),
                        13.,
                        p.muted,
                    ))
                })
                .children(self.preferences.events.iter().map(|e| {
                    text(self.event_label(e), 13., p.sub)
                        .line_height(px(28.))
                        .flex_none()
                })),
            ),
            Section::Statusline => {
                let labels = [
                    self.t("模型与推理", "Model + reasoning"),
                    self.t("当前目录", "Directory"),
                    self.t("Git 分支", "Git branch"),
                    self.t("剩余上下文", "Context left"),
                    self.t("已用上下文", "Context used"),
                    self.t("输入 Token", "Input tokens"),
                    self.t("输出 Token", "Output tokens"),
                    self.t("5 小时额度", "5h limit"),
                    self.t("每周额度", "Weekly limit"),
                ];
                let arg = self
                    .prefs
                    .appearance
                    .status_line(Tool::Codex)
                    .unwrap_or_else(|| {
                        self.t("跟随 Codex 本机配置", "Use local Codex configuration")
                            .into()
                    });
                (self.t("新建 Codex 终端时传入状态行配置，不改全局文件。可见字段取决于 CLI 版本和账户。","Applies to new Codex terminals only. Field support depends on CLI version and account."),
                body.child(self.switch(
                    "status-line",
                    self.t("自定义 Codex 状态行","Customize Codex status line"),
                    self.prefs.appearance.status_enabled,
                    |a| &mut a.status_enabled,
                    p, cx,
                ))
                    .child(text(arg,12.,p.sub).my(px(12.)).line_height(px(18.)).flex_none())
                    .child(self.order_rows(List::Status,&labels,p,cx)))
            }
            _ => (
                self.t(
                    "工作台底部左侧显示今日用量和会话信息，右侧显示系统资源。各组内按下方顺序排列，窄窗优先保留靠前项。",
                    "Usage and session details on the left, system resources on the right. Order applies within each group. Earlier items take priority in narrow windows.",
                ),
                body.child(self.switch(
                    "info-enabled",
                    self.t("显示终端信息栏", "Show terminal info"),
                    self.prefs.appearance.info_enabled,
                    |a| &mut a.info_enabled,
                    p,
                    cx,
                ))
                .child(self.info_bar((width-72.).max(0.),p).my(px(12.)))
                .child(self.order_rows(List::Info, &self.labels(), p, cx)),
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
