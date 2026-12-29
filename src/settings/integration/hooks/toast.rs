use super::*;
use gpui::{Pixels, Size, Task};

#[derive(Default)]
pub(crate) struct HookToasts {
    next: u64,
    cards: Vec<Card>,
}

struct Card {
    id: u64,
    tab: Option<u64>,
    title: String,
    tool: Tool,
    event: Event,
    timer: Option<Task<()>>,
}

impl HookToasts {
    pub(super) fn clear(&mut self) {
        self.cards.clear();
    }

    fn push(&mut self, tab: Option<u64>, title: String, tool: Tool, event: Event) -> &mut Card {
        self.next += 1;
        if self.cards.len() == 30 {
            self.cards.remove(0);
        }
        self.cards.push(Card {
            id: self.next,
            tab,
            title,
            tool,
            event,
            timer: None,
        });
        self.cards.last_mut().unwrap()
    }

    fn dismiss(&mut self, id: u64) {
        self.cards.retain(|card| card.id != id);
    }
}

impl Card {
    fn schedule(&mut self, delay: Option<Duration>, cx: &mut Context<Workspace>) {
        let id = self.id;
        // Replacing or dropping this handle cancels only this card's timer.
        self.timer = delay.map(|delay| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |ui, cx| {
                    ui.preferences.hook_toasts.dismiss(id);
                    cx.notify();
                });
            })
        });
    }
}

impl Workspace {
    pub(in crate::settings::integration) fn show_hook_toast(
        &mut self,
        tool: Tool,
        event: Event,
        tab: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        let prefs = &self.prefs.appearance.notifications;
        if !prefs.toast
            || matches!(
                event,
                Event::SessionStart | Event::Running | Event::Interrupted
            )
        {
            return;
        }
        let title = tab
            .and_then(|id| self.tab(id))
            .map(|t| self.tab_title(t))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| self.prefs.tool_label(tool).to_owned());
        self.preferences
            .hook_toasts
            .push(tab, title, tool, event)
            .schedule(prefs.close_delay(), cx);
    }

    pub(in crate::settings) fn reset_hook_timers(&mut self, cx: &mut Context<Self>) {
        let delay = self.prefs.appearance.notifications.close_delay();
        for card in &mut self.preferences.hook_toasts.cards {
            card.schedule(delay, cx);
        }
    }

    fn activate_hook_target(&mut self, id: u64, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let Some(tab) = self
            .preferences
            .hook_toasts
            .cards
            .iter()
            .find(|card| card.id == id)
            .and_then(|card| card.tab)
        else {
            return;
        };
        if !self.activate_tab(tab, window, cx) {
            self.preferences.hook_toasts.dismiss(id);
            self.show(
                self.t("该终端标签已关闭", "This terminal tab has been closed"),
                cx,
            );
            return;
        }
        self.preferences.hook_toasts.dismiss(id);
    }

    pub(crate) fn activate_tab(
        &mut self,
        tab: u64,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tab(tab).is_none() {
            return false;
        }
        if self.page == Page::Settings {
            self.leave_settings_for(None, cx);
            if self.page == Page::Settings {
                return false;
            }
        }
        self.select_tab(tab, cx);
        cx.activate(true);
        window.activate_window();
        window.focus(&self.focus, cx);
        true
    }

    pub(crate) fn hook_toast(
        &self,
        p: Theme,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let cards = &self.preferences.hook_toasts.cards;
        if cards.is_empty() {
            return None;
        }
        let width = (f32::from(size.width) - 48.).clamp(0., 356.);
        let right = (f32::from(size.width) - width - 24.).clamp(0., 64.);
        let bottom = self.bar_height() + if self.message.is_some() { 80. } else { 24. };
        let count = ((f32::from(size.height) - bottom - 48.) / 104.).clamp(1., 3.) as usize;
        Some(
            col()
                .absolute()
                .right(px(right))
                .bottom(px(bottom))
                .w(px(width))
                .gap(px(16.))
                .children(
                    cards[cards.len().saturating_sub(count)..]
                        .iter()
                        .map(|card| self.hook_card_view(card, p, cx)),
                ),
        )
    }

    fn hook_card_view(&self, card: &Card, p: Theme, cx: &Context<Self>) -> impl IntoElement {
        let id = card.id;
        let title = &card.title;
        let cli = match card.tool {
            Tool::Codex => "Codex CLI",
            Tool::Claude => "Claude Code",
            Tool::Kimi => "Kimi Code",
            Tool::Grok => "Grok Build",
            Tool::Pi => "Pi Agent",
            Tool::Agy => "Antigravity CLI",
            Tool::OpenCode => "OpenCode",
            _ => self.prefs.tool_label(card.tool),
        };
        let view = self.t("查看", "View");
        let (glyph, color, heading, action, subject) = match card.event {
            Event::Question => (
                "Info",
                0x2563eb,
                self.t("需要选择或回答", "Response Needed"),
                self.t("去回答", "Answer"),
                format!(
                    "{cli} {}",
                    self.t("需要选择或回答", "needs a selection or answer")
                ),
            ),
            Event::Reminder => (
                "Info",
                0x2563eb,
                self.t("提醒", "Attention"),
                view,
                format!("{cli} {}", self.t("提醒", "needs attention")),
            ),
            Event::Waiting => (
                "ShieldAlert",
                0xd97706,
                self.t("需要审批", "Approval Needed"),
                self.t("去处理", "Handle"),
                format!("{cli} {}", self.t("需要审批", "needs approval")),
            ),
            Event::Failure => (
                "CircleAlert",
                0xdc2626,
                self.t("执行失败", "Failed"),
                view,
                format!("{title} {}", self.t("执行失败", "failed")),
            ),
            Event::Finished if card.tool == Tool::Pi => (
                "CircleCheck",
                0x16a34a,
                self.t("本轮运行已结束", "Run Ended"),
                view,
                format!("{title} {}", self.t("本轮运行已结束", "run ended")),
            ),
            Event::Finished => (
                "CircleCheck",
                0x16a34a,
                self.t("任务完成", "Task Completed"),
                view,
                format!("{title} {}", self.t("已完成", "completed")),
            ),
            Event::Started => (
                "CircleCheck",
                0x16a34a,
                self.t("终端已启动", "Terminal started"),
                view,
                cli.to_owned(),
            ),
            Event::Failed => (
                "CircleAlert",
                0xdc2626,
                self.t("无法启动终端", "Launch failed"),
                view,
                cli.to_owned(),
            ),
            Event::Exited(code) => (
                "Info",
                0x2563eb,
                self.t("进程退出", "Exited"),
                view,
                code.map_or_else(|| cli.to_owned(), |n| format!("{cli} ({n})")),
            ),
            Event::Running | Event::SessionStart | Event::Interrupted => unreachable!(),
        };
        let source = if card.tab.is_some() {
            format!("{subject} · {}{title}", self.t("来自：", "From: "))
        } else {
            format!("{subject} · {}", self.t("外部终端", "External terminal"))
        };
        row()
            .id(("hook-toast", id))
            .relative()
            .occlude()
            .w_full()
            .min_h(px(88.))
            .flex_none()
            .rounded(px(7.))
            .border_1()
            .border_color(gpui::rgba(0x11182714))
            .bg(rgb(0xffffff))
            .shadow_lg()
            .pl(px(14.))
            .pr(px(42.))
            .py(px(14.))
            .gap(px(10.))
            .child(
                row()
                    .size(px(18.))
                    .flex_none()
                    .justify_center()
                    .child(icon(glyph, 16., color)),
            )
            .child(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        text(heading, 13., 0x111827)
                            .font_weight(FontWeight::SEMIBOLD)
                            .line_height(px(18.)),
                    )
                    .child(
                        text(&source, 12., 0x4b5563)
                            .line_height(px(18.))
                            .truncate()
                            .id(("hook-source", id))
                            .tooltip(p.tip(source)),
                    ),
            )
            .when(card.tab.is_some(), |el| {
                el.child(
                    row()
                        .id(("hook-action", id))
                        .flex_none()
                        .cursor_pointer()
                        .min_h(px(28.))
                        .px(px(11.))
                        .rounded(px(5.))
                        .bg(rgb(0x111827))
                        .hover(|s| s.bg(rgb(0x020617)))
                        .child(text(action, 12., 0xffffff).font_weight(FontWeight::SEMIBOLD))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            ui.activate_hook_target(id, window, cx)
                        })),
                )
            })
            .child(
                row()
                    .id(("close-hook-toast", id))
                    .absolute()
                    .top(px(10.))
                    .right(px(10.))
                    .size(px(20.))
                    .justify_center()
                    .cursor_pointer()
                    .group("hook-dismiss")
                    .child(
                        icon(CROSS, 20., 0x9ca3af)
                            .group_hover("hook-dismiss", |s| s.text_color(rgb(0x374151))),
                    )
                    .tooltip(p.tip(self.t("关闭通知", "Close notification")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.preferences.hook_toasts.dismiss(id);
                        cx.notify();
                    })),
            )
    }
}

#[test]
fn cards_keep_independent_targets_and_ignore_late_dismissals() {
    let mut queue = HookToasts::default();
    let first = queue
        .push(Some(1), "same".into(), Tool::Codex, Event::Finished)
        .id;
    let second = queue
        .push(Some(2), "same".into(), Tool::Codex, Event::Finished)
        .id;
    queue.dismiss(first);
    assert_eq!(queue.cards.len(), 1);
    assert_eq!(queue.cards[0].tab, Some(2));
    queue.clear();
    for _ in 0..32 {
        queue.push(None, "external".into(), Tool::Claude, Event::Reminder);
    }
    queue.dismiss(second);
    assert_eq!(queue.cards.len(), 30);
    assert!(queue.cards.iter().all(|c| c.tab.is_none() && c.id > second));
}
