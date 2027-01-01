//! 预览和背景随终端标签独立存在，关闭预览后不保留对话副本。
mod answers;
mod background;
pub(crate) mod markdown;
use crate::{model::Tool, style::*, workspace::Workspace};
use answers::Panel;
pub(crate) use background::Backdrop;
use gpui::{
    Context, Div, DragMoveEvent, ExternalPaths, Render, Window, div, prelude::*, px, relative, rgb,
};

const EYE: &str = "Eye";
const HIDE: &str = "EyeOff";

#[derive(Default)]
pub(crate) struct Preview {
    hidden: bool,
    panel: Option<Panel>,
    reply_selection: Option<(crate::subagents::Source, String)>,
    animating: std::rc::Rc<std::cell::Cell<bool>>,
}

#[derive(Clone, Copy)]
struct Resize(u64);

impl Render for Resize {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(1.))
    }
}

impl Workspace {
    pub(crate) fn has_terminal_background(&self) -> bool {
        !self.prefs.appearance.terminal.backdrop.empty()
    }
    pub(crate) fn background_visible(&self, id: u64) -> bool {
        self.tab(id).is_some_and(|t| !t.preview.hidden)
    }

    pub(crate) fn toggle_background(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) {
            tab.preview.hidden = !tab.preview.hidden;
            cx.notify();
        }
    }

    pub fn surface(&self, id: u64, cx: &Context<Self>) -> Div {
        let Some(tab) = self.tab(id) else {
            return div();
        };
        if self.chat_shown(id) {
            return div().size_full().child(self.chat_view(
                id,
                self.prefs.appearance.theme(self.prefs.light),
                cx,
            ));
        }
        let source = self.preview_source(id);
        let panel = tab
            .preview
            .panel
            .as_ref()
            .filter(|p| source == Some(&p.source));
        let p = Theme::new(
            crate::settings::contrast_ratio(self.prefs.appearance.background(self.prefs.light), 0)
                > crate::settings::contrast_ratio(
                    self.prefs.appearance.background(self.prefs.light),
                    0xffffff,
                ),
        );
        let tip = if panel.is_some() {
            self.t("关闭 Markdown 预览", "Close Markdown preview")
        } else if source.is_some() {
            self.t("预览当前会话的助手回答", "Preview assistant replies")
        } else if matches!(tab.tool, Tool::Codex | Tool::Claude) {
            self.t(
                "需先通过 Hook、历史续聊或标签菜单关联本机主会话",
                "Link a local session via hooks, history resume or the tab menu first",
            )
        } else {
            self.t(
                "此工具暂无可预览的会话",
                "Preview is not available for this tool",
            )
        };
        row()
            .size_full()
            .items_stretch()
            .overflow_hidden()
            .child(
                div()
                    .id(("terminal-file-target", id))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .when(
                        self.has_terminal_background() && self.background_visible(id),
                        |el| el.child(self.terminal_backdrop(tab, p)),
                    )
                    .child(self.terminal_grid(id, cx))
                    .drag_over::<crate::files::FileDrag>(move |s, _, _, _| {
                        s.bg(rgb(p.active)).opacity(0.86)
                    })
                    .drag_over::<ExternalPaths>(move |s, _, _, _| s.bg(rgb(p.active)).opacity(0.86))
                    .on_drop(
                        cx.listener(move |ui, drag: &crate::files::FileDrag, window, cx| {
                            cx.stop_propagation();
                            ui.drop_terminal_files(id, drag, window, cx);
                        }),
                    )
                    .on_drop(cx.listener(move |ui, paths: &ExternalPaths, window, cx| {
                        cx.stop_propagation();
                        ui.drop_terminal_paths(id, paths.paths(), window, cx);
                    }))
                    .when(self.chat_offered(id), |el| {
                        // 让出右侧滚动条与预览按钮。
                        el.child(
                            self.chat_switch(id, p, cx)
                                .absolute()
                                .top(px(5.))
                                .right(px(crate::surface::scrollbar::WIDTH + 39.))
                                .shadow_sm()
                                .bg(rgb(p.raised))
                                .occlude(),
                        )
                    })
                    .when(Tool::CLIS.contains(&tab.tool) || source.is_some(), |el| {
                        el.child(
                            p.icon_button(
                                ("answer-eye", id),
                                if panel.is_some() { HIDE } else { EYE },
                            )
                            .absolute()
                            .top(px(4.))
                            .right(px(crate::surface::scrollbar::WIDTH + 2.))
                            .size(px(31.))
                            .border_1()
                            .border_color(rgb(p.line))
                            .bg(rgb(p.panel))
                            .tooltip(p.tip(tip))
                            .when(source.is_none(), |button| {
                                button.opacity(0.42).cursor_default()
                            })
                            .when(source.is_some(), |button| {
                                button.on_click(
                                    cx.listener(move |ui, _, _, cx| ui.toggle_answers(id, cx)),
                                )
                            }),
                        )
                    }),
            )
            .when_some(panel, |el, panel| {
                el.child(
                    div()
                        .id(("answer-divider", id))
                        .h_full()
                        .w(px(6.))
                        .flex_none()
                        .cursor(gpui::CursorStyle::ResizeLeftRight)
                        .hover(move |s| s.bg(rgb(p.accent)))
                        .on_drag(Resize(id), |d, _, _, cx| cx.new(|_| *d)),
                )
                .child(
                    self.answer_panel(id, panel, p, cx)
                        .w(relative(panel.ratio))
                        .h_full()
                        .flex_none(),
                )
                .on_drag_move(cx.listener(
                    move |ui, event: &DragMoveEvent<Resize>, _, cx| {
                        if event.drag(cx).0 == id
                            && let Some(panel) = ui.answers_mut(id)
                        {
                            let width = f32::from(event.bounds.size.width).max(1.);
                            panel.ratio =
                                (f32::from(event.bounds.right() - event.event.position.x) / width)
                                    .clamp(
                                        crate::terminal_view::answers::PANEL_MIN,
                                        crate::terminal_view::answers::PANEL_MAX,
                                    );
                            cx.notify();
                        }
                    },
                ))
            })
    }
}
