mod hooks;
use super::{Section, appearance::INFO_COUNT};
use crate::platform::resources::{Demand, Sampler};
use crate::{
    model::Tool,
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{ClipboardItem, Div, Stateful, prelude::*, px, rgb};
pub(super) use hooks::HookNumber;
pub(crate) use hooks::{HookEditor, HookModule, HookStatus, HookToasts, Notifications};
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
    Question,
    Reminder,
    Finished,
}
pub(super) struct Notice {
    when: String,
    tool: Tool,
    event: Event,
    external: bool,
}

pub(crate) const HOOK_NOTIFICATION_TAG_PREFIX: &str = "cli-manager.hook.";

pub(crate) fn notification_tab(tag: &str) -> Option<u64> {
    tag.strip_prefix(HOOK_NOTIFICATION_TAG_PREFIX)?.parse().ok()
}

fn system_notification_message(
    source: &str,
    event: Event,
    project: &str,
    time: String,
) -> (String, String) {
    let (icon, action) = match event {
        Event::SessionStart => ("🚀", "会话开始"),
        Event::Running => ("⌨️", "新请求"),
        Event::Reminder => ("🔔", "需要关注"),
        Event::Waiting | Event::Question => ("🛡️", "待审批"),
        Event::Finished => ("✅", "已完成"),
        Event::Failure => ("❌", "执行错误"),
        Event::Started => ("🚀", "终端已启动"),
        Event::Failed => ("❌", "启动失败"),
        Event::Exited(_) => ("ℹ️", "进程退出"),
        Event::Interrupted => ("⚠️", "任务中断"),
    };
    let title = format!("CLI-Manager {icon} {action}");
    let summary = match event {
        Event::SessionStart => format!("{source} - {project} 会话已启动"),
        Event::Running => format!("{source} - {project} 已提交新请求"),
        Event::Reminder => format!("{source} - {project} 需要关注"),
        Event::Waiting | Event::Question => format!("{source} - {project} 需要你的审批"),
        Event::Finished => format!("{source} - {project} 执行完毕"),
        Event::Failure => format!("{source} - {project} 执行失败"),
        Event::Started => format!("{source} - {project} 终端已启动"),
        Event::Failed => format!("{source} - {project} 无法启动终端"),
        Event::Exited(Some(code)) => format!("{source} - {project} 进程以代码 {code} 退出"),
        Event::Exited(None) => format!("{source} - {project} 进程已退出"),
        Event::Interrupted => format!("{source} - {project} 任务中断"),
    };
    let id = uuid::Uuid::new_v4();
    let body = format!(
        "🏷️ 类型：{icon} {action}\n🧰 CLI：{source}\n📁 项目：{project}\n🕒 时间：{time}\n🆔 通知：{id}\n📌 内容：{summary}"
    );
    (title, body)
}

fn requested(
    info: impl Iterator<Item = usize>,
    cards: impl Iterator<Item = usize>,
    cpu_cat: bool,
    diagnostics: bool,
) -> Demand {
    let mut want = Demand {
        cpu: cpu_cat || diagnostics,
        memory: diagnostics,
        app: diagnostics,
        ..Demand::default()
    };
    for id in info {
        match id {
            6 => want.cpu = true,
            7 => want.memory = true,
            8 => want.app = true,
            11 | 12 => want.network = true,
            13 | 14 => want.disk = true,
            22 | 23 => want.gpu = cfg!(windows),
            _ => {}
        }
    }
    for id in cards {
        match id {
            0 => want.system = true,
            1 => want.cpu = true,
            2 => {
                want.memory = true;
                want.app = true;
            }
            3 => want.network = true,
            4 => want.disk = true,
            5 => want.gpu = cfg!(windows),
            6 => want.top = true,
            _ => {}
        }
    }
    want
}

impl Workspace {
    fn stats_demand(&self, visible: bool) -> Demand {
        if !visible {
            return Demand::default();
        }
        let prefs = &self.prefs.appearance;
        let bar = self.bar_height() > 0.;
        let panel = self.resources_open();
        requested(
            prefs.info_items().filter(|_| bar),
            prefs.sidebar.resource_items().filter(|_| panel),
            self.show_workspace_tools() && prefs.sidebar.cpu_cat,
            self.page == Page::Settings && matches!(self.section, Section::Developer),
        )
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
            let mut sampler: Option<Sampler> = None;
            let mut daily = crate::platform::resources::DailyTraffic::default();
            loop {
                let Ok((want, panel, bar)) = view.update_in(cx, |ui, window, _| {
                    (
                        ui.stats_demand(window.is_visible()),
                        ui.resources_open(),
                        ui.bar_height() > 0.,
                    )
                }) else {
                    break;
                };
                let mut delay = if panel && !bar {
                    Duration::from_millis(2500)
                } else {
                    Duration::from_secs(2)
                };
                if want == Demand::default() {
                    if let Some(worker) = sampler.take() {
                        daily = worker.pause();
                    }
                } else {
                    let baseline = std::mem::take(&mut daily);
                    let (worker, mut sample) = cx
                        .background_executor()
                        .spawn(async move {
                            let mut worker = sampler.unwrap_or_else(|| Sampler::resume(baseline));
                            let sample = worker.sample(want, std::time::Instant::now());
                            (worker, sample)
                        })
                        .await;
                    if worker.warming() {
                        delay = Duration::from_secs(1);
                    }
                    sampler = Some(worker);
                    if view
                        .update_in(cx, |ui, window, cx| {
                            if want != ui.stats_demand(window.is_visible())
                                || panel != ui.resources_open()
                            {
                                ui.refresh_stats();
                                return;
                            }
                            let prefs = &mut ui.preferences;
                            // Never replace a just-trimmed value with an older five-second sample.
                            if want.app
                                && (prefs.app_memory.optimizing
                                    || sample.app_at < prefs.app_memory.optimized_at())
                            {
                                sample.stats.app = prefs.stats.app;
                            }
                            if panel {
                                if prefs.samples.len() >= 48 {
                                    prefs.samples.pop_front();
                                }
                                prefs.samples.push_back(sample.stats);
                                prefs.machine = Some(sample.machine);
                            } else {
                                prefs.machine = None;
                            }
                            if panel
                                || prefs.stats != sample.stats
                                || prefs.top_processes != sample.top
                            {
                                prefs.sampled_at = Some((
                                    std::time::Instant::now(),
                                    jiff::Zoned::now().strftime("%H:%M:%S").to_string(),
                                ));
                                prefs.stats = sample.stats;
                                prefs.top_processes = sample.top;
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                Self::wait_for_sample(cx.background_executor().timer(delay), &refresh).await;
            }
        })
        .detach();
    }
    pub(crate) fn receive_notice(
        &mut self,
        tool: Tool,
        event: Event,
        tab: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let external = tab.is_none();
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
            Event::Reminder => Some("Notification"),
            Event::Waiting | Event::Question if matches!(tool, Tool::Claude | Tool::Grok) => {
                Some("Notification")
            }
            Event::Waiting | Event::Question => Some("PermissionRequest"),
            Event::Finished => Some("Stop"),
            Event::Failure => Some("StopFailure"),
            Event::Interrupted => None,
        };
        let project = tab
            .and_then(|id| self.tab(id))
            .map(|t| self.tab_title(t))
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| {
                if external {
                    self.t("外部终端", "External terminal").to_owned()
                } else {
                    self.prefs.tool_label(tool).to_owned()
                }
            });
        if let Some(name) = native {
            n.targets.dispatch(name, tool.command(), &project);
        }
        let alert = n.alerts(tool, event);
        let entry = Notice {
            when: jiff::Zoned::now().strftime("%H:%M:%S").to_string(),
            tool,
            event,
            external,
        };
        let label = self.event_label(&entry);
        let (system_title, system_body) = system_notification_message(
            self.prefs.tool_label(tool),
            event,
            &project,
            jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string(),
        );
        let notification_tag = tab.map(|id| format!("{HOOK_NOTIFICATION_TAG_PREFIX}{id}"));
        let msg = format!(
            "{}\n{} · {}\n{}",
            self.t("CLI-Manager 通知", "CLI-Manager notification"),
            self.prefs.tool_label(tool),
            project,
            label
        );
        self.preferences.events.insert(0, entry);
        self.preferences.events.truncate(30);
        self.notify_hook(msg, system_title, system_body, notification_tag, alert, cx);
        self.show_hook_toast(tool, event, tab, cx);
    }
    pub(super) fn event_label(&self, entry: &Notice) -> String {
        let label = match entry.event {
            Event::SessionStart => self.t("会话启动", "Session started").to_owned(),
            Event::Running => self.t("运行中", "Running").to_owned(),
            Event::Interrupted => self.t("任务中断", "Task interrupted").to_owned(),
            Event::Failure => self.t("执行失败", "Task failed").to_owned(),
            Event::Reminder => self.t("提醒", "Attention").to_owned(),
            Event::Question => self.t("需要选择或回答", "Response Needed").to_owned(),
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
            self.t("套餐额度", "Plan quota"),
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
            0 => tab.map_or_else(none, |t| self.tab_tool_label(t).into()),
            1 => tab
                .and_then(|t| t.provider.as_deref())
                .unwrap_or("—")
                .to_string(),
            2 => session.map_or_else(none, |s| format!("{} × {}", s.size.cols, s.size.rows)),
            3 => format!("{} px", self.prefs.font_size),
            4 => self.tabs.iter().filter(|t| t.live()).count().to_string(),
            // 远程标签只显示对方项目的分支。
            5 => match tab.and_then(|t| t.remote.as_ref()) {
                Some(meta) => meta.git_branch.clone(),
                None => self.branch.clone(),
            }
            .unwrap_or_else(none),
            6 => stats.cpu.map_or_else(none, |v| format!("{v}%")),
            7 => stats.memory.map_or_else(none, |v| format!("{v}%")),
            8 => stats
                .app
                .map_or_else(none, |v| super::app_memory::bytes(v.main.bytes)),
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
            "CLI-Manager {} · {} / {} · GPUI / {}\n{} · {} · {} · {}\n{} · {} · {}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH,
            if cfg!(windows) { "ConPTY" } else { "PTY" },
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

#[cfg(test)]
mod monitor_tests {
    use super::*;

    #[test]
    fn notification_tag_resolves_only_its_tab() {
        assert_eq!(notification_tab("cli-manager.hook.42"), Some(42));
        assert_eq!(notification_tab("other.42"), None);
        assert_eq!(notification_tab("cli-manager.hook.invalid"), None);
        assert_eq!(notification_tab("cli-manager.hook.42.extra"), None);
    }

    #[test]
    fn system_notification_matches_master_hook_format() {
        let (title, body) = system_notification_message(
            "Claude Code",
            Event::Reminder,
            "demo",
            "2026-12-29 15:12:51".to_owned(),
        );
        assert_eq!(title, "CLI-Manager 🔔 需要关注");
        assert!(body.contains("🧰 CLI：Claude Code"));
        assert!(body.contains("📁 项目：demo"));
        assert!(body.contains("🕒 时间：2026-12-29 15:12:51"));
        assert!(body.contains("📌 内容：Claude Code - demo 需要关注"));

        let (title, body) = system_notification_message(
            "Claude Code",
            Event::Finished,
            "demo",
            "2026-12-29 15:12:51".to_owned(),
        );
        assert_eq!(title, "CLI-Manager ✅ 已完成");
        assert!(body.contains("📌 内容：Claude Code - demo 执行完毕"));
    }

    fn demand(info: &[usize], cards: &[usize]) -> Demand {
        requested(info.iter().copied(), cards.iter().copied(), false, false)
    }

    #[test]
    fn only_visible_consumers_request_a_metric() {
        assert_eq!(demand(&[0, 1, 15, 21], &[]), Demand::default());
        assert_eq!(
            demand(&[12], &[4, 6]),
            Demand {
                network: true,
                disk: true,
                top: true,
                ..Demand::default()
            }
        );
        assert_eq!(
            demand(&[8], &[]),
            Demand {
                app: true,
                ..Demand::default()
            }
        );
        assert_eq!(
            demand(&[], &[2]),
            Demand {
                app: true,
                memory: true,
                ..Demand::default()
            }
        );
        assert_eq!(
            demand(&[22, 23], &[5]),
            Demand {
                gpu: cfg!(windows),
                ..Demand::default()
            }
        );
        assert_eq!(
            requested(std::iter::empty(), std::iter::empty(), true, false),
            demand(&[6], &[])
        );
        assert_eq!(
            requested(std::iter::empty(), std::iter::empty(), false, true),
            demand(&[], &[1, 2])
        );
    }
}
