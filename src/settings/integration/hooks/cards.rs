use super::*;
use crate::settings::native::EXTRA;
use gpui::rgba;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HookStatus {
    Missing,
    Absent,
    Partial,
    Installed,
    Unsupported,
    Conflict,
    Pending,
    Error,
    Checking,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HookModule {
    Start,
    Running,
    Attention,
    Stop,
    Failure,
    Subagent,
    Feature,
}

impl Notifications {
    pub(crate) fn enabled(&self, tool: Tool) -> bool {
        match tool {
            Tool::Claude => self.bridges[0],
            Tool::Codex => self.bridges[1],
            _ => EXTRA
                .iter()
                .position(|&t| t == tool)
                .is_some_and(|i| self.extra[i]),
        }
    }

    // CLI-Manager shares bells by native event type, not by card or CLI.
    fn bell(&self, tool: Tool, module: HookModule) -> Option<bool> {
        use HookModule::*;
        Some(match module {
            Start => self.session_start,
            Running => self.running,
            Attention if matches!(tool, Tool::Claude | Tool::Grok) => {
                self.attention.unwrap_or(self.waiting)
            }
            Attention => self.waiting,
            Stop => self.finished,
            Failure => self.failure,
            _ => return None,
        })
    }

    fn toggle(&mut self, tool: Tool, module: HookModule) {
        use HookModule::*;
        match module {
            Start => self.session_start ^= true,
            Running => self.running ^= true,
            Attention if matches!(tool, Tool::Claude | Tool::Grok) => {
                self.attention = Some(!self.attention.unwrap_or(self.waiting))
            }
            Attention => {
                self.attention.get_or_insert(self.waiting);
                self.waiting ^= true;
            }
            Stop => self.finished ^= true,
            Failure => self.failure ^= true,
            _ => {}
        }
    }

    pub(in crate::settings::integration) fn alerts(&self, tool: Tool, event: Event) -> bool {
        use HookModule::*;
        let module = match event {
            Event::SessionStart => Start,
            Event::Running => Running,
            Event::Waiting => Attention,
            Event::Finished | Event::Interrupted => Stop,
            Event::Failure => Failure,
            _ => return true,
        };
        self.bell(tool, module) == Some(true)
    }
}

impl Workspace {
    fn hook_status_label(&self, s: HookStatus) -> &'static str {
        use HookStatus::*;
        match s {
            Missing => self.t("目录未设置", "No directory"),
            Absent => self.t("未安装", "Not installed"),
            Partial => self.t("部分安装", "Partial"),
            Installed => self.t("已安装", "Installed"),
            Unsupported => self.t("暂不支持", "Unsupported"),
            Conflict => self.t("配置冲突", "Conflict"),
            Pending => self.t("待审核", "Review required"),
            Error => self.t("检查失败", "Check failed"),
            Checking => self.t("检查中…", "Checking…"),
        }
    }
    pub(crate) fn bridge_panel(
        &self,
        tool: Tool,
        hint: &str,
        status: HookStatus,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        use HookStatus::*;
        let n = &self.prefs.appearance.notifications;
        let extra = EXTRA.iter().position(|&t| t == tool);
        let idx = usize::from(tool == Tool::Codex);
        let open = extra.map_or(n.bridge_open[idx], |i| n.extra_open[i]);
        let enabled = n.enabled(tool);
        let key = extra.map_or(idx, |i| 2 + i);
        let name = match tool {
            Tool::Codex => "Codex CLI",
            Tool::Pi => "Pi Agent",
            _ => tool.label(),
        };
        let title = format!("{name} {}", self.t("Hook 桥接", "Hook bridge"));
        let color = match status {
            Installed => p.green,
            Absent | Checking => p.sub,
            Conflict | Error => p.red,
            _ => {
                if p.light_surface() {
                    0x996018
                } else {
                    0xffc36a
                }
            }
        };
        let toggle = move |ui: &mut Self, cx: &mut Context<Self>| {
            if ui.provider_writable(cx) {
                let n = &mut ui.prefs.appearance.notifications;
                if let Some(i) = extra {
                    n.extra_open[i] ^= true;
                } else {
                    n.bridge_open[idx] ^= true;
                }
                ui.save();
                cx.notify();
            }
        };
        let head = row()
            .gap(px(12.))
            .child(
                row()
                    .id(("bridge-expand", key))
                    .cursor_pointer()
                    .flex_1()
                    .min_w_0()
                    .gap(px(12.))
                    .child(
                        row()
                            .flex_none()
                            .size(px(32.))
                            .justify_center()
                            .rounded_lg()
                            .bg(rgb(p.bg))
                            .child(crate::editor::tool_icon(tool, p)),
                    )
                    .child(description(&title, hint, p))
                    .child(
                        p.badge(self.hook_status_label(status))
                            .rounded_full()
                            .text_color(rgb(color))
                            .bg(rgba(color << 8 | 0x20)),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| toggle(ui, cx))),
            )
            .child(
                self.preference_switch(
                    ("bridge-enable", key),
                    enabled,
                    p,
                    move |ui, cx| {
                        let n = &mut ui.prefs.appearance.notifications;
                        if let Some(i) = extra {
                            n.extra[i] ^= true;
                        } else {
                            n.bridges[idx] ^= true;
                        }
                        ui.refresh_hook_status(cx);
                    },
                    cx,
                )
                .tooltip(p.tip(self.t(
                    "影响新启动的 CLI 及外部事件，不修改原生配置",
                    "Affects new CLI launches and external events, not installed hooks",
                ))),
            )
            .child(
                p.icon_button(("bridge-arrow", key), if open { UP } else { DOWN })
                    .on_click(cx.listener(move |ui, _, _, cx| toggle(ui, cx))),
            );
        col()
            .flex_none()
            .min_w_0()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .rounded(px(11.))
            .px(px(16.))
            .py(px(13.))
            .gap(px(13.))
            .child(head.when(open, |h| {
                h.pb(px(12.)).border_b_1().border_color(rgb(p.line))
            }))
            .when(open && !enabled, |c| {
                c.child(
                    text(
                        self.t(
                            "桥接已关闭。仍可检查和管理配置，开启后对新会话生效。",
                            "Bridge off. Configuration is still editable; enable for new sessions.",
                        ),
                        12.,
                        p.sub,
                    )
                    .px(px(12.))
                    .py(px(9.))
                    .bg(rgb(p.bg))
                    .rounded_md(),
                )
            })
    }

    fn module_title(&self, tool: Tool, m: HookModule) -> (&'static str, &'static str) {
        use HookModule::*;
        match m {
            Start => (self.t("会话启动", "Session Start"), PLAY),
            Running => (self.t("运行中", "Running"), "M2 12h5l3-9 4 18 3-9h5"),
            Attention if tool == Tool::Kimi => (self.t("审批生命周期", "Approval Lifecycle"), GEAR),
            Attention if tool == Tool::Codex => (
                self.t("需要审批", "Approval Needed"),
                "M12 2l8 4v6q0 6-8 10-8-4-8-10V6z M12 7v5 M12 16h.1",
            ),
            Attention => (self.t("待审批", "Awaiting Approval"), BELL),
            Stop => (
                match tool {
                    Tool::Kimi => self.t("完成 / 中断", "Completed / Interrupted"),
                    Tool::Codex => self.t("完成", "Completed"),
                    _ => self.t("任务完成", "Task Completed"),
                },
                "M22 12a10 10 0 1 1-4-8 M8 12l4 4L22 5",
            ),
            Failure => (
                self.t("执行失败", "Failed"),
                "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0 M9 9l6 6 M9 15l6-6",
            ),
            Subagent => (self.t("子 Agent", "Subagent"), LAYERS),
            Feature => (
                self.t("Hooks 功能", "Hooks Feature"),
                "M8 6h8a6 6 0 0 1 0 12H8A6 6 0 0 1 8 6 M18 12a2 2 0 1 1-4 0 2 2 0 0 1 4 0",
            ),
        }
    }
    pub(crate) fn hook_grid(
        &self,
        tool: Tool,
        items: &[(HookModule, HookStatus)],
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        col()
            .gap(px(12.))
            .flex_none()
            .children(items.chunks(2).map(|pair| {
                row()
                    .gap(px(12.))
                    .children(
                        pair.iter()
                            .map(|&(module, state)| self.hook_tile(tool, module, state, p, cx)),
                    )
                    .when(pair.len() == 1, |r| r.child(row().flex_1()))
            }))
    }

    fn hook_tile(
        &self,
        tool: Tool,
        module: HookModule,
        state: HookStatus,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        use HookStatus::*;
        let n = &self.prefs.appearance.notifications;
        let idx = Tool::CLIS
            .iter()
            .position(|&t| t == tool)
            .unwrap_or_default();
        let id = idx * 8 + module as usize;
        let (title, glyph) = self.module_title(tool, module);
        let installed = state == Installed;
        let color = match state {
            Installed => p.green,
            Partial | Pending | Conflict | Error => {
                if p.light_surface() {
                    0x9b5700
                } else {
                    0xf8ba60
                }
            }
            _ => p.muted,
        };
        let can_edit = !matches!(state, Missing | Checking | Unsupported | Error | Conflict);
        let bell = n.bell(tool, module);
        let live = n.system || n.flash;
        let bell_tip = if !live {
            self.t(
                "请先启用系统通知或任务栏提醒",
                "Enable system or taskbar notifications first",
            )
        } else if bell == Some(true) {
            self.t(
                "关闭同类事件的系统通知及任务栏提醒",
                "Mute this event across tools",
            )
        } else {
            self.t(
                "开启同类事件的系统通知及任务栏提醒",
                "Notify for this event across tools",
            )
        };
        let badge_text = if installed {
            if p.light_surface() { 0xffffff } else { p.bg }
        } else {
            p.text
        };
        let label = self.hook_status_label(if state == Missing { Absent } else { state });
        let badge = p
            .badge(label)
            .rounded_full()
            .text_size(px(10.))
            .text_color(rgb(badge_text))
            .bg(if installed {
                rgb(color)
            } else {
                rgba(color << 8 | 0x46)
            });
        let bottom = row()
            .gap(px(6.))
            .h(px(25.))
            .child(badge)
            .when_some(bell, |r, on| {
                let bell_color = if on { p.blue } else { p.muted };
                let muted = "M3 3l18 18 M5 7v7l-2 3h12 M9 4a7 7 0 0 1 10 6v5 M9 20a4 4 0 0 0 6 0";
                let button = row()
                    .id(("event-bell", id))
                    .size(px(26.))
                    .justify_center()
                    .rounded_md()
                    .when(on, |b| b.bg(rgba(p.blue << 8 | 0x30)))
                    .child(icon(if on { BELL } else { muted }, 14., bell_color))
                    .tooltip(p.tip(bell_tip))
                    .when(live, |b| {
                        b.cursor_pointer()
                            .hover(move |s| s.bg(rgba(p.blue << 8 | 0x48)))
                    })
                    .when(!live, |b| b.opacity(0.45))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.stop_propagation();
                        if live && ui.provider_writable(cx) {
                            ui.prefs.appearance.notifications.toggle(tool, module);
                            ui.save();
                            cx.notify();
                        }
                    }));
                r.child(button)
            });
        col()
            .id(("hook-tile", id))
            .flex_1()
            .min_w_0()
            .h(px(126.))
            .gap(px(6.))
            .justify_center()
            .items_center()
            .rounded(px(10.))
            .border_1()
            .border_color(rgba(color << 8 | if installed { 0x78 } else { 0x29 }))
            .bg(if matches!(state, Absent | Missing | Checking) {
                rgb(p.bg)
            } else {
                rgba(color << 8 | 0x12)
            })
            .when(!n.enabled(tool), |t| t.opacity(0.56))
            .child(
                row()
                    .size(px(34.))
                    .rounded_lg()
                    .justify_center()
                    .bg(rgba(color << 8 | 0x22))
                    .child(icon(glyph, 20., color)),
            )
            .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM))
            .child(bottom)
            .when(can_edit, |t| {
                t.cursor_pointer()
                    .hover(move |s| s.border_color(rgb(color)).bg(rgba(color << 8 | 0x23)))
                    .tooltip(p.tip(if installed {
                        self.t("预览移除此模块", "Review removal")
                    } else {
                        self.t("预览安装或补全此模块", "Review installation or repair")
                    }))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if matches!(tool, Tool::Claude | Tool::Codex) {
                            ui.review_primary_module(tool, module, cx);
                        } else {
                            ui.review_extra_module(tool, module, cx);
                        }
                    }))
            })
    }
}

#[test]
fn bells_share_native_event_not_tool_or_popup() {
    let mut n = Notifications {
        waiting: false,
        finished: false,
        ..Default::default()
    };
    n.toggle(Tool::Claude, HookModule::Attention);
    assert!(n.alerts(Tool::Grok, Event::Waiting));
    assert!(!n.alerts(Tool::Codex, Event::Waiting));
    n.toggle(Tool::Kimi, HookModule::Attention);
    assert!(n.alerts(Tool::Codex, Event::Waiting));
    n.toggle(Tool::Pi, HookModule::Stop);
    assert!(n.alerts(Tool::Claude, Event::Finished));
    assert!(n.toast);
    assert!(!n.enabled(Tool::PowerShell));
}
