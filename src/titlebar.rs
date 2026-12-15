use crate::{
    style::{Theme, logo, row, text},
    workspace::Workspace,
};
use gpui::{Div, FontWeight, Role, Window, WindowControlArea as Area, div, prelude::*, px, rgb};

impl Workspace {
    pub fn title_bar(&self, window: &Window, p: Theme, _cx: &Context<Self>) -> Div {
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
                .w(px(46.))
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
        row()
            .flex_none()
            .w_full()
            .h(px(30.))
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
                    .child(logo(18., p.accent))
                    .child(text("FarDock", 12., ink).font_weight(FontWeight::SEMIBOLD)),
            )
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
