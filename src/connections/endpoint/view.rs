use super::{Endpoint, Feedback, Field, Field::*, SCHEMES, Tool, Workspace};
use crate::{connections::merge_no_proxy, editor::provider::KeyInput, style::*};
use gpui::{
    Anchor, AnchoredPositionMode, Bounds, Context, Div, anchored, deferred, div, point, prelude::*,
    px, rgb, size,
};

const EYE: &str = "M2 12Q12 -3 22 12Q12 27 2 12ZM15 12a3 3 0 1 1-6 0a3 3 0 0 1 6 0";
const HIDE: &str = "M3 3l18 18 M8 6Q15 2 22 12l-3 4 M5 8l-3 4Q9 22 16 18 M10 10a3 3 0 0 0 4 4";
const UP: &str = "M6 15l6-6 6 6";

impl Endpoint {
    fn input(
        &self,
        ui: &Workspace,
        target: Option<Tool>,
        field: Field,
        p: Theme,
        cx: &Context<Workspace>,
    ) -> Div {
        let (name, placeholder) = match field {
            Host => (ui.t("服务器地址", "Server address"), "127.0.0.1"),
            Port => (ui.t("端口", "Port"), "7897"),
            User => (ui.t("用户名", "Username"), ui.t("可选", "Optional")),
            Password => (ui.t("密码", "Password"), ui.t("可选", "Optional")),
            Bypass => (
                ui.t(
                    "绕过列表（NO_PROXY，可选）",
                    "Bypass list (NO_PROXY, optional)",
                ),
                "localhost,127.0.0.1,.corp.local",
            ),
        };
        let active = self.focus == Some(field);
        let line = &self.lines[field as usize];
        let content = if field == Password && !self.show_password {
            // 只把占位符交给绘制逻辑，不能直接使用按字节移动的 ASCII 密钥编辑器。
            let key = KeyInput {
                value: "*".repeat(line.query.chars().count()).into(),
                cursor: line.cursor_chars(),
                all: line.all,
            };
            ui.secret_input(&key, active, placeholder, p, cx)
        } else if active {
            ui.line_field(line, placeholder, p, cx)
        } else {
            let blank = line.query.is_empty();
            let value = if blank {
                placeholder
            } else {
                line.query.as_str()
            };
            row()
                .flex_1()
                .min_w_0()
                .px(px(9.))
                .border_1()
                .border_color(rgb(p.line))
                .child(text(value, 13., if blank { p.muted } else { p.text }).truncate())
        };
        let group = target.is_some() as usize;
        let mut input = row().gap(px(4.)).min_w_0().child(
            content
                .h(px(32.))
                .bg(rgb(p.bg))
                .rounded_md()
                .id(("proxy-input", group * 5 + field as usize))
                .cursor_text()
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if let Some(form) = ui.endpoint_mut(target)
                        && form.focus == Some(field)
                    {
                        form.focus = None;
                        ui.preedit.clear();
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.blur_other_endpoint(target);
                    ui.preedit.clear();
                    if let Some(form) = ui.endpoint_mut(target)
                        && form.focus != Some(field)
                    {
                        form.select(field);
                    }
                    cx.notify();
                })),
        );
        if field == Password {
            let (glyph, hint) = if self.show_password {
                (HIDE, ui.t("隐藏密码", "Hide password"))
            } else {
                (EYE, ui.t("显示密码", "Show password"))
            };
            input = input.child(
                p.icon_button(("proxy-reveal", group), glyph)
                    .tooltip(p.tip(hint))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.blur_other_endpoint(target);
                        if let Some(form) = ui.endpoint_mut(target) {
                            form.show_password = !form.show_password;
                        }
                        cx.notify();
                    })),
            );
        }
        col()
            .min_w_0()
            .gap(px(5.))
            .when(field == Port, |el| el.w(px(92.)).flex_none())
            .when(field != Port, |el| el.flex_1())
            .child(text(name, 12.5, p.text).truncate())
            .child(input)
    }

    fn scheme_picker(
        &self,
        ui: &Workspace,
        target: Option<Tool>,
        p: Theme,
        cx: &Context<Workspace>,
    ) -> Div {
        let group = target.is_some() as usize;
        let open = self.menu.is_some();
        let button = p
            .button(("proxy-protocol", group), "")
            .w_full()
            .bg(rgb(p.bg))
            .child(text(SCHEMES[self.scheme].to_ascii_uppercase(), 12., p.text).flex_1())
            .child(icon(if open { UP } else { DOWN }, 13., p.muted))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.blur_other_endpoint(target);
                ui.preedit.clear();
                if let Some(form) = ui.endpoint_mut(target) {
                    form.blur();
                    form.menu = (!open).then_some(form.scheme);
                }
                cx.notify();
            }));
        let mut picker = col().relative().child(button);
        if let Some(cursor) = self.menu {
            let menu = col()
                .id(("proxy-protocols", group))
                .p(px(4.))
                .w(px(134.))
                .bg(rgb(p.panel))
                .occlude()
                .rounded_lg()
                .shadow_lg()
                .border_1()
                .border_color(rgb(p.line))
                .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                    if let Some(form) = ui.endpoint_mut(target) {
                        form.menu = None;
                    }
                    cx.notify();
                }))
                .children(SCHEMES.iter().enumerate().map(|(idx, scheme)| {
                    row()
                        .id(("proxy-option", group * SCHEMES.len() + idx))
                        .h(px(29.))
                        .px(px(8.))
                        .rounded_md()
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .when(cursor == idx, |el| el.bg(rgb(p.active)))
                        .child(text(scheme.to_ascii_uppercase(), 12.5, p.text).flex_1())
                        .when(self.scheme == idx, |el| {
                            el.child(icon(CHECK, 13., p.accent))
                        })
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.clear_proxy_error(target);
                            if let Some(form) = ui.endpoint_mut(target) {
                                form.choose_scheme(idx);
                            }
                            cx.notify();
                        }))
                }));
            picker = picker.child(
                div().absolute().left_0().top_0().child(
                    deferred(
                        anchored()
                            .position_mode(AnchoredPositionMode::Local)
                            .attach(
                                Bounds::new(Default::default(), size(px(118.), px(32.))),
                                Anchor::BottomLeft,
                            )
                            .offset(point(px(0.), px(4.)))
                            .snap_to_window_with_margin(px(8.))
                            .child(menu),
                    )
                    .with_priority(4),
                ),
            );
        }
        col()
            .w(px(118.))
            .flex_none()
            .gap(px(5.))
            .child(text(ui.t("代理类型", "Protocol"), 12.5, p.text))
            .child(picker)
    }
}

impl Workspace {
    pub(in crate::connections) fn endpoint_fields(
        &self,
        target: Option<Tool>,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Some(draft) = self.endpoint(target) else {
            return div();
        };
        let group = target.is_some() as usize;
        let field = |f| draft.input(self, target, f, p, cx);
        let narrow = width < 480.;
        let compact = width < 340.;
        let configured = !draft.auth_open && draft.has_auth();
        let auth = row()
            .id(("proxy-auth", group))
            .h(px(32.))
            .gap(px(5.))
            .flex_none()
            .cursor_pointer()
            .px(px(4.))
            .rounded_md()
            .hover(move |s| s.bg(rgb(p.hover)))
            .when(configured, |el| {
                el.child(div().size(px(6.)).bg(rgb(p.accent)).rounded_full())
            })
            .child(text(
                if configured {
                    self.t("认证（已填）", "Auth configured")
                } else {
                    self.t("认证（可选）", "Auth (optional)")
                },
                12.5,
                p.sub,
            ))
            .child(icon(if draft.auth_open { UP } else { DOWN }, 13., p.muted))
            .on_click(cx.listener(move |ui, _, _, cx| {
                ui.blur_other_endpoint(target);
                ui.preedit.clear();
                if let Some(form) = ui.endpoint_mut(target) {
                    form.blur();
                    form.auth_open = !form.auth_open;
                }
                cx.notify();
            }));
        let mut server = row()
            .w_full()
            .gap(px(9.))
            .items_end()
            .child(draft.scheme_picker(self, target, p, cx))
            .when(!compact, |el| el.child(field(Host)))
            .child(field(Port));
        let mut form = col().w_full().gap(px(10.)).flex_none();
        if narrow {
            form = form
                .child(server)
                .when(compact, |el| el.child(row().child(field(Host))))
                .child(row().child(auth));
        } else {
            server = server.child(auth);
            form = form.child(server);
        }
        if draft.auth_open {
            form = if compact {
                form.child(row().child(field(User)))
                    .child(row().child(field(Password)))
            } else {
                form.child(row().gap(px(10.)).child(field(User)).child(field(Password)))
            };
        }
        let hint = format!(
            "{}{}",
            self.t(
                "逗号分隔；将自动合并本地回环保护，实际注入：",
                "Comma-separated; includes loopback protection: "
            ),
            merge_no_proxy(draft.value(Bypass))
        );
        form = form.child(
            col()
                .gap(px(4.))
                .child(row().child(field(Bypass)))
                .child(text(hint, 11.5, p.muted)),
        );
        form
    }

    pub(in crate::connections) fn proxy_test_controls(
        &self,
        target: Option<Tool>,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Some(draft) = self.endpoint(target) else {
            return div();
        };
        let group = target.is_some() as usize;
        let feedback = &draft.feedback;
        let testing = matches!(feedback, Feedback::Checking(_));
        let color = match feedback {
            Feedback::Idle | Feedback::Checking(_) => p.muted,
            Feedback::Reachable(_) => p.green,
            _ => p.red,
        };
        let error = draft.input_error(self.lang());
        let message = error.map_or_else(|| feedback.message(self.lang()), str::to_owned);
        let ink = if error.is_some() { p.red } else { color };
        let button = p
            .button(("proxy-test", group), "")
            .gap(px(6.))
            .child(icon(PLAY, 13., p.sub))
            .child(text(self.t("测试连接", "Test connection"), 12.5, p.text))
            .tooltip(p.tip(self.t(
                "只测试 TCP 端口，不验证认证或转发。",
                "TCP only; does not test credentials or forwarding.",
            )))
            .when(testing, |el| el.opacity(0.5).cursor_default())
            .when(!testing, |el| {
                el.on_click(cx.listener(move |ui, _, _, cx| ui.test_proxy(target, cx)))
            });
        row()
            .flex_1()
            .min_w_0()
            .gap(px(10.))
            .justify_between()
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .when(!message.is_empty(), |el| {
                        el.child(div().flex_none().size(px(6.)).rounded_full().bg(rgb(ink)))
                            .child(text(message, 12., ink).flex_1())
                    }),
            )
            .child(button)
    }
}
