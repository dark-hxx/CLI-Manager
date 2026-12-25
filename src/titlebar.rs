mod layout;

use crate::{
    style::{Theme, logo, row, symbols, text},
    workspace::Workspace,
};
use gpui::{
    Div, FontWeight, Role, Window, WindowControlArea as Area, div, prelude::*, px, rgb, rgba,
};

const HEIGHT: f32 = if cfg!(target_os = "macos") { 32. } else { 26. };
const WINDOW_BUTTON_WIDTH: f32 = 40.;

/// 标题栏字标：强调色粗体「CLI」配常规字重「Manager」，窗口失焦时整体转为弱化色。
fn wordmark(p: Theme, active: bool) -> Div {
    let ink = |color| if active { color } else { p.muted };
    row()
        .flex_none()
        .whitespace_nowrap()
        // 字标不随界面字体变化，避免等宽字体拉散字距。
        .when(cfg!(windows), |el| el.font_family("Segoe UI"))
        .child(text("CLI", 13., ink(p.accent)).font_weight(FontWeight::BOLD))
        .child(text("-", 13., p.muted).px(px(0.5)))
        .child(text("Manager", 13., ink(p.text)).font_weight(FontWeight::NORMAL))
}

impl Workspace {
    pub fn title_bar(&self, window: &Window, p: Theme, cx: &Context<Self>) -> Div {
        if self.immersive && self.page != crate::workspace::Page::Settings
            || !cfg!(target_os = "macos") && (!cfg!(windows) || window.is_fullscreen())
        {
            return div();
        }

        let ink = if !window.is_window_active() {
            p.muted
        } else if cfg!(target_os = "macos") {
            p.text
        } else {
            p.sub
        };
        let (zoom_icon, zoom_label) = if window.is_maximized() {
            (symbols::RESTORE, self.t("还原", "Restore"))
        } else {
            (symbols::SQUARE, self.t("最大化", "Maximize"))
        };

        // 命中区互不覆盖。由 Windows 处理拖动、双击、贴靠和系统按钮；
        // Close 发送 WM_CLOSE，沿用 Workspace 的 on_window_should_close 确认。
        let control = |id: &'static str, area: Area, glyph, label: &'static str| {
            row()
                .id(id)
                .group(id)
                .role(Role::Button)
                .aria_label(label)
                .window_control_area(area)
                .flex_none()
                .w(px(WINDOW_BUTTON_WIDTH))
                .h_full()
                .justify_center()
                .text_color(rgb(ink))
                .hover(move |style| {
                    if area == Area::Close {
                        style.bg(rgb(p.red)).text_color(rgb(0xffffff))
                    } else {
                        style.bg(rgb(p.hover)).text_color(rgb(p.text))
                    }
                })
                .when(area != Area::Max, |el| el.tooltip(p.tip(label)))
                .child(
                    p.status(glyph, if area == Area::Max { 12. } else { 14. }, ink)
                        .group_hover(id, move |style| {
                            style.text_color(rgb(if area == Area::Close {
                                0xffffff
                            } else {
                                p.text
                            }))
                        }),
                )
        };
        let open = self.menu.as_ref().is_some_and(|m| m.layout.is_some());
        let label = self.t("自定义工作区布局", "Customize workspace layout");
        let enabled = !self.restoring
            && self.confirm.is_none()
            && self.editor.is_none()
            && self.tree_edit.is_none()
            && self.preedit.is_empty();
        let highlight = rgba(p.primary << 8 | 0x24);
        let outline = rgba(p.primary << 8 | 0x61);
        let layout = row()
            .id("customize-layout")
            .group("customize-layout")
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            .flex_none()
            .mx(px(3.))
            .w(px(24.))
            .h(px(22.))
            .justify_center()
            .rounded(px(5.))
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(rgba(p.raised << 8 | 0x6b))
            .when(open && enabled, |button| {
                button.bg(highlight).border_color(outline)
            })
            .when(!enabled, |el| el.opacity(0.42))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .when(self.menu.is_none(), |el| el.tooltip(p.tip(label)))
                    .hover(move |s| s.bg(highlight).border_color(outline))
                    .active(move |style| style.bg(rgb(p.pressed)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.menu = (!open).then(crate::projects::Menu::layout);
                        cx.notify();
                    }))
            })
            .child(
                p.status(
                    symbols::MORE,
                    15.,
                    if open && enabled { p.primary } else { p.sub },
                )
                .when(enabled, |icon| {
                    icon.group_hover("customize-layout", move |s| s.text_color(rgb(p.primary)))
                }),
            );
        if cfg!(target_os = "macos") {
            // The native traffic lights overlay the left edge of a transparent title bar.
            return row()
                .flex_none()
                .w_full()
                .h(px(HEIGHT))
                .bg(rgb(if self.prefs.light { p.panel } else { p.rail }))
                .child(
                    row()
                        .flex_1()
                        .h_full()
                        .on_mouse_down(gpui::MouseButton::Left, |event, window, cx| {
                            if event.click_count == 2 {
                                window.titlebar_double_click();
                            } else if !window.is_fullscreen() {
                                window.start_window_move();
                            }
                            cx.stop_propagation();
                        })
                        .justify_center()
                        .pl(px(30.))
                        .child(wordmark(p, window.is_window_active())),
                )
                .child(layout);
        }
        row()
            .relative()
            .flex_none()
            .w_full()
            .h(px(HEIGHT))
            .bg(rgb(if self.prefs.light { p.panel } else { p.rail }))
            .when(self.prefs.light, |el| {
                // 内描边不参与布局，拖动区和系统按钮保留完整的 26 px 命中高度。
                el.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .h(px(1.))
                        .bg(rgba(p.line << 8 | 0x3d)),
                )
            })
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .window_control_area(Area::Drag)
                    .px(px(10.))
                    .gap(px(8.))
                    .child(logo(16.).rounded(px(3.)))
                    .child(wordmark(p, window.is_window_active())),
            )
            .child(layout)
            .child(control(
                "window-min",
                Area::Min,
                symbols::MINUS,
                self.t("最小化", "Minimize"),
            ))
            .child(control("window-zoom", Area::Max, zoom_icon, zoom_label))
            .child(control(
                "window-close",
                Area::Close,
                symbols::X,
                self.t("关闭", "Close"),
            ))
    }
}
