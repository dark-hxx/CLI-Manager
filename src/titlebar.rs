mod layout;

use crate::{
    style::{Theme, logo, row, symbols, text},
    workspace::Workspace,
};
use gpui::{Div, FontWeight, Role, Window, WindowControlArea as Area, div, prelude::*, px, rgb};

const HEIGHT: f32 = if cfg!(target_os = "macos") { 32. } else { 26. };
const WINDOW_BUTTON_WIDTH: f32 = 40.;

impl Workspace {
    pub fn title_bar(&self, window: &Window, p: Theme, cx: &Context<Self>) -> Div {
        if !cfg!(target_os = "macos") && (!cfg!(windows) || window.is_fullscreen()) {
            return div();
        }

        let ink = if window.is_window_active() {
            p.text
        } else {
            p.muted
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
                        style.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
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
        let layout = row()
            .id("customize-layout")
            .role(Role::Button)
            .aria_label(label)
            .aria_expanded(open)
            .flex_none()
            .mx(px(3.))
            .w(px(24.))
            .h(px(22.))
            .justify_center()
            .rounded(px(5.))
            .when(open, |button| button.bg(rgb(p.active)))
            .when(!enabled, |el| el.opacity(0.45))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .when(self.menu.is_none(), |el| el.tooltip(p.tip(label)))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .active(move |style| style.bg(rgb(p.pressed)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.menu = (!open).then(crate::projects::Menu::layout);
                        cx.notify();
                    }))
            })
            .child(p.symbol(symbols::MORE, 15.));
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
                        .child(text("CLI-Manager", 13., ink).font_weight(FontWeight::SEMIBOLD)),
                )
                .child(layout);
        }
        row()
            .flex_none()
            .w_full()
            .h(px(HEIGHT))
            .bg(rgb(if self.prefs.light { p.panel } else { p.rail }))
            .when(self.prefs.light, |el| {
                el.border_b_1()
                    .border_color(rgb(crate::settings::mix(p.panel, p.line, 24)))
            })
            .child(
                row()
                    .flex_1()
                    .h_full()
                    .window_control_area(Area::Drag)
                    .px(px(10.))
                    .gap(px(8.))
                    .child(logo(16.))
                    .child(text("CLI-Manager", 13., p.text).font_weight(FontWeight::SEMIBOLD)),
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
