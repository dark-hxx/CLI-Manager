mod layout;

use crate::{
    style::{MORE, Theme, bold_icon, logo, row, text},
    workspace::Workspace,
};
use gpui::{Div, FontWeight, Role, Window, WindowControlArea as Area, div, prelude::*, px, rgb};

const HEIGHT: f32 = 26.;
const WINDOW_BUTTON_WIDTH: f32 = 40.;

impl Workspace {
    pub fn title_bar(&self, window: &Window, p: Theme, cx: &Context<Self>) -> Div {
        if !cfg!(windows) || window.is_fullscreen() {
            return div();
        }

        let ink = if window.is_window_active() {
            p.text
        } else {
            p.muted
        };
        let (zoom_icon, zoom_label) = if window.is_maximized() {
            ("\u{e923}", self.t("还原", "Restore"))
        } else {
            ("\u{e922}", self.t("最大化", "Maximize"))
        };

        // 命中区互不覆盖。由 Windows 处理拖动、双击、贴靠和系统按钮；
        // Close 发送 WM_CLOSE，沿用 Workspace 的 on_window_should_close 确认。
        let control = |id: &'static str, area: Area, glyph: &'static str, label: &'static str| {
            row()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .window_control_area(area)
                .flex_none()
                .w(px(WINDOW_BUTTON_WIDTH))
                .h_full()
                .justify_center()
                .font_family("Segoe MDL2 Assets")
                .text_size(px(10.))
                .text_color(rgb(ink))
                .hover(move |style| {
                    if area == Area::Close {
                        style.bg(rgb(0xc42b1c)).text_color(rgb(0xffffff))
                    } else {
                        style.bg(rgb(p.hover)).text_color(rgb(p.text))
                    }
                })
                .when(area != Area::Max, |el| el.tooltip(p.tip(label)))
                .child(glyph)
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
            .bg(rgb(if open { p.active } else { p.panel }))
            .when(!enabled, |el| el.opacity(0.42))
            .when(enabled, |el| {
                el.cursor_pointer()
                    .when(self.menu.is_none(), |el| el.tooltip(p.tip(label)))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.menu = (!open).then(crate::projects::Menu::layout);
                        cx.notify();
                    }))
            })
            .child(bold_icon(MORE, 15., if open { p.accent } else { p.sub }));
        row()
            .flex_none()
            .w_full()
            .h(px(HEIGHT))
            .bg(rgb(p.rail))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                row()
                    .flex_1()
                    .h_full()
                    .window_control_area(Area::Drag)
                    .px(px(12.))
                    .gap(px(7.))
                    .child(logo(16., p.accent))
                    .child(text("FarDock", 13., ink).font_weight(FontWeight::SEMIBOLD)),
            )
            .child(layout)
            .child(control(
                "window-min",
                Area::Min,
                "\u{e921}",
                self.t("最小化", "Minimize"),
            ))
            .child(control("window-zoom", Area::Max, zoom_icon, zoom_label))
            .child(control(
                "window-close",
                Area::Close,
                "\u{e8bb}",
                self.t("关闭", "Close"),
            ))
    }
}
