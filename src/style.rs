use gpui::{
    AnyView, App, Div, ElementId, FontWeight, Stateful, Svg, Window, div, prelude::*, px, rgb, svg,
};

struct Hint(String, Theme);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        text(&self.0, 12., self.1.text)
            .max_w(px(470.))
            .overflow_hidden()
            .font_family("Segoe UI")
            .bg(rgb(self.1.panel))
            .border_1()
            .border_color(rgb(self.1.line))
            .rounded_md()
            .px(px(9.))
            .py(px(5.))
            .shadow_md()
    }
}

#[derive(Copy, Clone)]
pub struct Theme {
    pub bg: u32,
    pub rail: u32,
    pub nav: u32,
    pub panel: u32,
    pub line: u32,
    pub hover: u32,
    pub text: u32,
    pub sub: u32,
    pub muted: u32,
    pub accent: u32,
    pub active: u32,
    pub primary: u32,
    pub on_primary: u32,
    pub red: u32,
    pub green: u32,
    pub blue: u32,
}
impl Theme {
    pub fn light_surface(&self) -> bool {
        crate::settings::contrast_ratio(self.bg, 0)
            > crate::settings::contrast_ratio(self.bg, 0xffffff)
    }

    pub fn tip(
        self,
        label: impl AsRef<str> + 'static,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |_, cx| cx.new(|_| Hint(label.as_ref().to_owned(), self)).into()
    }

    pub fn new(light: bool) -> Self {
        if light {
            Self {
                bg: 0xf8fafc,
                rail: 0xeff3f7,
                nav: 0xeff3f7,
                panel: 0xffffff,
                line: 0xdce3ea,
                hover: 0xe4ebf2,
                text: 0x172334,
                sub: 0x475a71,
                muted: 0x63748a,
                accent: 0xb34333,
                active: 0xfce6e2,
                primary: 0xb84234,
                on_primary: 0xffffff,
                red: 0xbc454f,
                green: 0x177344,
                blue: 0x3767c4,
            }
        } else {
            Self {
                bg: 0x1b1919,
                rail: 0x231f1f,
                nav: 0x1d1b1b,
                panel: 0x292627,
                line: 0x383333,
                hover: 0x343031,
                text: 0xf4efec,
                sub: 0xd5cac5,
                muted: 0xaaa3a3,
                accent: 0xef806c,
                active: 0x47302e,
                primary: 0xc95845,
                on_primary: 0xffffff,
                red: 0xff736e,
                green: 0x89d7a2,
                blue: 0x80b7ff,
            }
        }
    }

    pub fn button(self, id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
        row()
            .id(id)
            .h(px(32.))
            .px(px(11.))
            .gap(px(7.))
            .justify_center()
            .rounded_md()
            .flex_none()
            .cursor_pointer()
            .border_1()
            .border_color(rgb(self.line))
            .bg(rgb(self.panel))
            .text_color(rgb(self.text))
            .text_size(gpui::rems(13. / 16.))
            .hover(move |s| s.bg(rgb(self.hover)).border_color(rgb(self.muted)))
            .when(!label.is_empty(), |d| d.child(label))
    }
    pub fn primary(self, id: impl Into<ElementId>) -> Stateful<Div> {
        row()
            .id(id)
            .h(px(38.))
            .px(px(16.))
            .gap(px(9.))
            .justify_center()
            .rounded_md()
            .flex_none()
            .cursor_pointer()
            .bg(rgb(self.primary))
            .text_color(rgb(self.on_primary))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.bg(rgb(self.primary)).opacity(0.88))
    }
    pub fn icon_button(self, id: impl Into<ElementId>, path: &'static str) -> Stateful<Div> {
        row()
            .id(id)
            .size(px(28.))
            .justify_center()
            .rounded_md()
            .cursor_pointer()
            .flex_none()
            .hover(move |s| s.bg(rgb(self.hover)))
            .child(icon(path, 16., self.sub))
    }
    pub fn badge(self, label: impl Into<String>) -> Div {
        div()
            .flex_none()
            .text_size(px(11.))
            .px(px(6.))
            .py(px(2.))
            .rounded_sm()
            .bg(rgb(self.hover))
            .text_color(rgb(self.sub))
            .child(label.into())
    }
}

pub fn row() -> Div {
    div().flex().flex_row().items_center()
}
pub fn col() -> Div {
    div().flex().flex_col()
}
pub fn text(label: impl Into<String>, sz: f32, color: u32) -> Div {
    div()
        .text_size(gpui::rems(sz / 16.))
        .text_color(rgb(color))
        .child(label.into())
}
pub fn dot(color: u32) -> Div {
    div().size(px(7.)).rounded_full().flex_none().bg(rgb(color))
}

pub const GRID: &str = "M3 4h18v16H3z M3 9h18 M9 9v11";
pub const HISTORY: &str = "M4 11a8 8 0 1 1 2 7 M4 5v6h6 M12 8v5l3 2";
pub const REFRESH: &str = "M20 10a8 8 0 1 0 0 5 M20 4v6h-6";
pub const LAYERS: &str = "M2 7l10-5 10 5-10 5z M2 12l10 5 10-5 M2 17l10 5 10-5";
pub const FILE: &str = "M5 3h9l5 5v13H5z M14 3v6h5 M9 13h6 M9 17h4";
pub const BACK: &str = "M10 5l-7 7 7 7 M3 12h17";
pub const GEAR: &str = "M9 3h6l.5 2.5L18 7l2-.5 2 4-2 2v2l1.5 2-3 4-2.5-1-2 1-.5 2h-4l-.7-2.4-2-.9-2 1L2 16l2-2v-3l-1.5-2 2.5-4 2.3 1L9 5z M15.3 12a3.3 3.3 0 1 1-6.6 0 3.3 3.3 0 1 1 6.6 0";
pub const FOLDER: &str =
    "M2.5 6a2 2 0 0 1 2-2H10l2.5 3H20a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H4.5a2 2 0 0 1-2-2z M3 10h18";
pub const NODE_COLORS: [u32; 8] = [
    0xe76860, 0xe39143, 0xd7ad38, 0x3cb37f, 0x28aaa9, 0x4794ed, 0x846fee, 0xc666bc,
];
pub const PLAY: &str = "M7 4l12 8-12 8z";
pub const STOP: &str = "M20 12a8 8 0 1 1-16 0 8 8 0 1 1 16 0M10 10h4v4h-4z";
pub const PALETTE: &str =
    "M21 11a9 9 0 1 0-9 10c2 0 2-2 1-3-2-3 0-4 3-4s5-1 5-3M6 12h1M8 8h1M12 6h1M16 9h1";
pub const SLIDERS: &str =
    "M3 6h4m4 0h10M3 12h10m4 0h4M3 18h5m4 0h9M7 4h4v4H7zM13 10h4v4h-4zM8 16h4v4H8z";
pub const ADD: &str = "M5 12h14 M12 5v14";
pub const TRANSFER: &str = "M3 7h17l-4-4 M21 17H4l4 4 M16 11l4-4 M8 13l-4 4";
pub const CHEVRON: &str = "M9 6l6 6-6 6";
pub const DOWN: &str = "M6 9l6 6 6-6";
pub const PIN: &str = "M9 3h6l1 8 3 4H5l3-4 1-8 M12 15v6";
pub const PEN: &str = "M4 16L16 4l4 4L8 20H4z M14 6l4 4";
pub const MORE: &str = "M4 12h1 M11 12h1 M18 12h1";
pub const SPLIT_DOWN: &str = "M3 5h18v14H3z M3 12h18";
pub const EXTERNAL: &str = "M12 5H4v15h15v-8 M20 4l-11 11 M13 4h7v7";
pub const TERMINAL: &str = "M4 6l6 6-6 6 M12 18h8";
pub const ARROW: &str = "M4 12h16 M14 6l6 6-6 6";
pub const SPLIT: &str = "M3 6q0-2 2-2h14q2 0 2 2v12q0 2-2 2H5q-2 0-2-2z M12 4v16";
pub const CROSS: &str = "M6 6l12 12 M18 6L6 18";
pub const BRANCH: &str = "M6 3v12 M9 18a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M21 6a3 3 0 1 1-6 0 3 3 0 1 1 6 0 M18 9c0 7-9 3-11 6";
pub const TRASH: &str = "M3 6h18 M9 6V3h6v3 M5 6l1.5 15h11L19 6 M10 10v7 M14 10v7";
pub const COPY: &str = "M8 9h12v12H8z M4 15H3V3h12v2";
pub const PASTE: &str = "M8 5H5v16h14V5h-3 M9 3h6v4H9z M9 12h6 M9 16h4";
pub const SEARCH: &str = "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0 M15 15l6 6";
pub const CODE: &str = "M8 6l-6 6 6 6 M16 6l6 6-6 6 M14 3l-4 18";
pub const STAR: &str = "M12 2v20 M2 12h20 M5 5l14 14 M5 19L19 5 M16 3L8 21 M3 8l18 8";
pub const PANEL: &str = "M3 4h18v16H3z M9 4v16 M5.5 8h1 M5.5 11h1";
pub const CHECK: &str = "M4 12l5 5L20 6";
pub const MINUS: &str = "M5 12h14";
pub const COMMAND: &str =
    "M9 9H6a3 3 0 1 1 3-3v12a3 3 0 1 1-3-3h12a3 3 0 1 1-3 3V6a3 3 0 1 1 3 3H9";
pub const GLOBE: &str =
    "M2 12a10 10 0 1 1 20 0a10 10 0 1 1-20 0 M2 12h20 M12 2c-6 5-6 15 0 20 M12 2c6 5 6 15 0 20";
pub const SUN: &str = "M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0 M12 2v2 M12 20v2 M2 12h2 M20 12h2 M5 5l1.5 1.5 M17.5 17.5L19 19 M5 19l1.5-1.5 M17.5 6.5L19 5";
pub const MOON: &str = "M20.5 14a9 9 0 0 1-11-11A9 9 0 1 0 20.5 14z";

pub fn darken(color: u32) -> u32 {
    (color & 0xfefefe) >> 1
}
pub fn sheen(top: u32, bottom: u32) -> gpui::Background {
    gpui::linear_gradient(
        180.,
        gpui::linear_color_stop(rgb(top), 0.),
        gpui::linear_color_stop(rgb(bottom), 1.),
    )
}

pub fn icon(path: &str, sz: f32, color: u32) -> Svg {
    draw_icon(path, sz, color, "none", 1.8)
}

pub fn bold_icon(path: &str, sz: f32, color: u32) -> Svg {
    draw_icon(path, sz, color, "none", 2.8)
}

pub fn filled_icon(path: &str, sz: f32, color: u32) -> Svg {
    draw_icon(path, sz, color, "white", 1.8)
}

fn draw_icon(path: &str, sz: f32, color: u32, fill: &str, stroke: f32) -> Svg {
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{path}" stroke="white" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round" fill="{fill}"/></svg>"#
    );
    svg()
        .data(data.as_bytes())
        .size(px(sz))
        .flex_none()
        .text_color(rgb(color))
}
pub fn codex_mark(size: f32, color: u32) -> Svg {
    svg()
        .data(br##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="24" height="24" viewBox="0 0 24 24">
            <g fill="none" stroke="white" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round">
                <path id="arc" d="M8.85 13.82V7.25L13.4 4.62A5.25 5.25 0 0 1 21.12 10.91"/>
                <use xlink:href="#arc" transform="rotate(60 12 12)"/>
                <use xlink:href="#arc" transform="rotate(120 12 12)"/>
                <use xlink:href="#arc" transform="rotate(180 12 12)"/>
                <use xlink:href="#arc" transform="rotate(240 12 12)"/>
                <use xlink:href="#arc" transform="rotate(300 12 12)"/>
            </g>
        </svg>"##)
        .size(px(size)).flex_none().text_color(rgb(color))
}

pub fn logo(sz: f32, color: u32) -> Svg {
    svg().data(br#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48"><path fill="white" d="M5 32h39l-7 8H13zM23 4v24H6zM27 12v16h13z"/></svg>"#)
        .size(px(sz)).text_color(rgb(color))
}

// 在滚动区域外绘制，避免指示条随内容一起滚动或参与子项索引。
pub fn scroll_hint(handle: &gpui::ScrollHandle, p: Theme) -> impl IntoElement + use<> {
    let handle = handle.clone();
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let bounds = handle.bounds();
            let max = f32::from(handle.max_offset().y);
            let track = f32::from(bounds.size.height) - 8.;
            if max < 1. || track <= 12. {
                return;
            }
            let height = (track * track / (track + max)).max(12.);
            let location = (-f32::from(handle.offset().y) / max).clamp(0., 1.);
            let y = 4. + (track - height) * location;
            window.paint_quad(
                gpui::fill(
                    gpui::Bounds::new(
                        gpui::point(bounds.right() - px(6.), bounds.top() + px(y)),
                        gpui::size(px(4.), px(height)),
                    ),
                    gpui::rgba((p.muted << 8) | 0x72),
                )
                .corner_radii(px(2.)),
            );
        },
    )
    .absolute()
    .inset_0()
}
