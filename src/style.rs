pub mod symbols;

use gpui::{
    AnyView, App, Div, ElementId, FontWeight, SharedString, Stateful, Svg, Window, div, prelude::*,
    px, rgb, svg,
};

struct Hint(String, Theme, f32);

impl Render for Hint {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        text(&self.0, 12., self.1.text)
            .mt(px(self.2))
            .max_w(px(470.))
            .overflow_hidden()
            .bg(rgb(self.1.panel))
            .border_1()
            .border_color(rgb(self.1.line))
            .rounded(px(6.))
            .line_height(gpui::rems(18. / 16.))
            .px(px(10.))
            .py(px(6.))
            .shadow_md()
    }
}

pub(crate) const BUTTON_HEIGHT: f32 = 28.;
pub(crate) const BUTTON_GAP: f32 = 6.;
pub(crate) const BUTTON_RADIUS: f32 = 10.;

const SYNTAX_LIGHT: [u32; 8] = [
    0x8022b0, 0x00766b, 0x795e26, 0x098658, 0xa31515, 0x16803d, 0x0451a5, 0x1538b5,
];
const SYNTAX_DARK: [u32; 8] = [
    0xc586c0, 0x4ec9b0, 0xdcdcaa, 0xb5cea8, 0xce9178, 0x75a868, 0x9cdcfe, 0xd7ba7d,
];

#[derive(Copy, Clone, PartialEq, Eq)]
pub struct Theme {
    pub classic: bool,
    pub bg: u32,
    pub rail: u32,
    pub nav: u32,
    pub panel: u32,
    pub raised: u32,
    pub line: u32,
    pub hover: u32,
    pub pressed: u32,
    pub text: u32,
    pub sub: u32,
    pub muted: u32,
    pub accent: u32,
    pub active: u32,
    pub primary: u32,
    pub primary_hover: u32,
    pub on_primary: u32,
    pub red: u32,
    pub green: u32,
    pub blue: u32,
    /// 代码高亮：关键字、类型、函数、数字、字符串、注释、属性、运算符。
    pub syntax: [u32; 8],
}
impl Theme {
    pub(crate) fn menu_surface(self) -> u32 {
        crate::settings::mix(self.bg, self.text, 4)
    }

    pub(crate) fn menu_border(self) -> gpui::Rgba {
        gpui::rgba((self.line << 8) | if self.light_surface() { 0x94 } else { 0x42 })
    }

    pub(crate) fn menu_separator(self) -> gpui::Rgba {
        gpui::rgba((self.line << 8) | 0x5c)
    }

    pub(crate) fn menu_shadows(self) -> Vec<gpui::BoxShadow> {
        if self.light_surface() {
            vec![
                gpui::BoxShadow {
                    color: gpui::rgba((self.text << 8) | 0x12).into(),
                    offset: gpui::point(px(0.), px(6.)),
                    blur_radius: px(16.),
                    spread_radius: px(0.),
                    inset: false,
                },
                gpui::BoxShadow {
                    color: gpui::rgba((self.text << 8) | 0x0d).into(),
                    offset: gpui::point(px(0.), px(1.)),
                    blur_radius: px(3.),
                    spread_radius: px(0.),
                    inset: false,
                },
            ]
        } else {
            vec![
                gpui::BoxShadow {
                    color: gpui::rgba(0x00000057).into(),
                    offset: gpui::point(px(0.), px(14.)),
                    blur_radius: px(34.),
                    spread_radius: px(0.),
                    inset: false,
                },
                gpui::BoxShadow {
                    color: gpui::rgba(0x00000033).into(),
                    offset: gpui::point(px(0.), px(2.)),
                    blur_radius: px(6.),
                    spread_radius: px(0.),
                    inset: false,
                },
            ]
        }
    }

    pub(crate) fn floating_menu(self, id: impl Into<ElementId>) -> Stateful<Div> {
        col()
            .id(id)
            .occlude()
            .p(px(4.))
            .rounded(px(10.))
            .border_1()
            .border_color(self.menu_border())
            .bg(rgb(self.menu_surface()))
            .shadow(self.menu_shadows())
    }

    pub fn light_surface(&self) -> bool {
        crate::settings::contrast_ratio(self.bg, 0)
            > crate::settings::contrast_ratio(self.bg, 0xffffff)
    }

    pub fn tip(
        self,
        label: impl AsRef<str> + 'static,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView {
        move |_, cx| cx.new(|_| Hint(label.as_ref().to_owned(), self, 0.)).into()
    }

    pub(crate) fn tree_tip(
        self,
        label: impl Into<String>,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let label = label.into();
        move |_, cx| cx.new(|_| Hint(label.clone(), self, 24.)).into()
    }

    pub fn new(light: bool) -> Self {
        if light {
            Self {
                classic: false,
                bg: 0xf8fafc,
                rail: 0xeff3f7,
                nav: 0xeff3f7,
                panel: 0xffffff,
                raised: 0xe9edf2,
                line: 0xdce3ea,
                hover: 0xe4ebf2,
                pressed: 0xd6dee7,
                text: 0x172334,
                sub: 0x475a71,
                muted: 0x63748a,
                accent: 0xb34333,
                active: 0xfce6e2,
                primary: 0xb84234,
                primary_hover: 0xa73b2e,
                on_primary: 0xffffff,
                red: 0xbc454f,
                green: 0x177344,
                blue: 0x3767c4,
                syntax: SYNTAX_LIGHT,
            }
        } else {
            Self {
                classic: false,
                bg: 0x1b1919,
                rail: 0x231f1f,
                nav: 0x1d1b1b,
                panel: 0x292627,
                raised: 0x312e2e,
                line: 0x383333,
                hover: 0x343031,
                pressed: 0x40302f,
                text: 0xf4efec,
                sub: 0xd5cac5,
                muted: 0xaaa3a3,
                accent: 0xef806c,
                active: 0x47302e,
                primary: 0xc95845,
                primary_hover: 0xd87060,
                on_primary: 0xffffff,
                red: 0xff736e,
                green: 0x89d7a2,
                blue: 0x80b7ff,
                syntax: SYNTAX_DARK,
            }
        }
    }

    pub fn button(self, id: impl Into<ElementId>, label: &'static str) -> Stateful<Div> {
        row()
            .id(id)
            .h(px(BUTTON_HEIGHT))
            .px(px(10.))
            .gap(px(BUTTON_GAP))
            .justify_center()
            .rounded(px(BUTTON_RADIUS))
            .flex_none()
            .cursor_pointer()
            .border_1()
            .border_color(gpui::transparent_black())
            .bg(rgb(self.raised))
            .text_color(rgb(self.text))
            .text_size(gpui::rems(12. / 16.))
            .font_weight(FontWeight::MEDIUM)
            .hover(move |style| style.bg(rgb(self.hover)))
            .active(move |style| style.bg(rgb(self.pressed)))
            .when(!label.is_empty(), |d| d.child(label))
    }
    pub fn primary(self, id: impl Into<ElementId>) -> Stateful<Div> {
        let shade = if self.on_primary == 0xffffff {
            0
        } else {
            0xffffff
        };
        let pressed = crate::settings::mix(self.primary_hover, shade, 20);
        row()
            .id(id)
            .h(px(BUTTON_HEIGHT))
            .px(px(10.))
            .gap(px(BUTTON_GAP))
            .justify_center()
            .rounded(px(BUTTON_RADIUS))
            .flex_none()
            .cursor_pointer()
            .bg(rgb(self.primary))
            .text_color(rgb(self.on_primary))
            .text_size(gpui::rems(12. / 16.))
            .font_weight(FontWeight::MEDIUM)
            .hover(move |style| style.bg(rgb(self.primary_hover)))
            .active(move |style| style.bg(rgb(pressed)))
    }
    pub fn icon_button(self, id: impl Into<ElementId>, path: &'static str) -> Stateful<Div> {
        row()
            .id(id)
            .size(px(28.))
            .justify_center()
            .rounded(px(9.))
            .cursor_pointer()
            .flex_none()
            .hover(move |s| s.bg(rgb(self.hover)))
            .active(move |style| style.bg(rgb(self.pressed)))
            .child(self.home(path, 16., self.sub))
    }
    /// 分段控件底槽和选中滑块的 RGBA。用半透明叠加，放在面板、卡片或弹窗上都分得清。
    pub(crate) fn segment_colors(self) -> [u32; 2] {
        let text = self.text << 8;
        if self.light_surface() {
            let thumb = crate::settings::mix(self.panel, 0xffffff, 60);
            [text | 0x14, (thumb << 8) | 0xff]
        } else {
            [text | 0x0f, text | 0x26]
        }
    }
    /// 分段控件的底槽，选项用 `segment` 放入。各页共用，不再单独配选中色。
    pub fn segmented(self) -> Div {
        let [track, _] = self.segment_colors();
        row()
            .flex_none()
            .p(px(2.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(gpui::rgba(track))
    }
    /// 分段控件的一个选项。带图标时 `label` 传空，由调用方添加内容和无障碍名称。
    pub fn segment(
        self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        selected: bool,
    ) -> Stateful<Div> {
        let label = label.into();
        let [_, thumb] = self.segment_colors();
        // 选中与否字重和边框宽度一致，切换时文字不会左右移动。
        row()
            .id(id)
            .role(gpui::Role::Button)
            .aria_selected(selected)
            .h(px(26.))
            .px(px(11.))
            .gap(px(6.))
            .flex_none()
            .justify_center()
            .rounded(px(6.))
            .border_1()
            .border_color(gpui::transparent_black())
            .cursor_pointer()
            .text_size(gpui::rems(12. / 16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(if selected { self.text } else { self.sub }))
            .when(selected, |el| {
                el.bg(gpui::rgba(thumb))
                    .border_color(gpui::rgba((self.text << 8) | 0x14))
                    .shadow_sm()
            })
            .when(!selected, |el| {
                el.hover(move |s| {
                    s.bg(gpui::rgba((self.text << 8) | 0x0e))
                        .text_color(rgb(self.text))
                })
                .active(move |s| s.bg(gpui::rgba((self.text << 8) | 0x1a)))
            })
            .when(!label.is_empty(), |el| {
                el.aria_label(label.clone())
                    .child(div().min_w_0().truncate().child(label))
            })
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
/// 侧栏标题栏操作统一图标尺寸和颜色，点击区域仍为 20px。
pub(crate) const HEADER_ICON: f32 = 12.;

pub(crate) fn header_button(
    id: impl Into<ElementId>,
    glyph: impl IntoElement,
    theme: Theme,
) -> Stateful<Div> {
    row()
        .id(id)
        .size(px(20.))
        .flex_none()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(move |style| style.bg(rgb(theme.hover)))
        .active(move |style| style.bg(rgb(theme.pressed)))
        .child(glyph)
}

pub fn dot(color: u32) -> Div {
    div().size(px(7.)).rounded_full().flex_none().bg(rgb(color))
}

pub const GRID: &str = "LayoutPanelLeft";
pub const HISTORY: &str = "History";
pub const REFRESH: &str = "RefreshCw";
pub const LAYERS: &str = "Layers";
pub const FILE: &str = "FileText";
pub const BACK: &str = "ArrowLeft";
pub const GEAR: &str = "Settings";
pub const FOLDER: &str = "Folder";
pub const NODE_COLORS: [u32; 8] = [
    0xe76860, 0xe39143, 0xd7ad38, 0x3cb37f, 0x28aaa9, 0x4794ed, 0x846fee, 0xc666bc,
];
pub const PLAY: &str = "Play";
pub const STOP: &str = "CircleStop";
pub const PALETTE: &str = "Palette";
pub const SLIDERS: &str = "SlidersHorizontal";
pub const ADD: &str = "Plus";
pub const TRANSFER: &str = "ArrowLeftRight";
pub const CHEVRON: &str = "ChevronRight";
pub const DOWN: &str = "ChevronDown";
pub const PIN: &str = "Pin";
pub const PEN: &str = "Pencil";
pub const MORE: &str = "Ellipsis";
pub const SPLIT_DOWN: &str = "SquareSplitVertical";
pub const EXTERNAL: &str = "ExternalLink";
pub const TERMINAL: &str = "Terminal";
pub const BOT: &str = "Bot";
pub const ARROW: &str = "ArrowRight";
pub const SPLIT: &str = "SquareSplitHorizontal";
pub const CROSS: &str = "X";
pub const BRANCH: &str = "GitBranch";
pub const TRASH: &str = "Trash2";
pub const COPY: &str = "Copy";
pub const PASTE: &str = "ClipboardPaste";
pub const SEARCH: &str = "Search";
pub const CODE: &str = "CodeXml";
pub const PANEL: &str = "PanelLeft";
pub const CHECK: &str = "Check";
pub const MINUS: &str = "Minus";
pub const COMMAND: &str = "Command";
pub const GLOBE: &str = "Globe";
pub const SUN: &str = "Sun";
pub const MOON: &str = "Moon";

pub fn sheen(top: u32, bottom: u32) -> gpui::Background {
    gpui::linear_gradient(
        180.,
        gpui::linear_color_stop(rgb(top), 0.),
        gpui::linear_color_stop(rgb(bottom), 1.),
    )
}

pub fn icon(path: &str, size: f32, color: u32) -> Svg {
    svg()
        .path(path.to_owned())
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

pub fn logo(size: f32) -> gpui::Img {
    crate::artwork::image(
        if size <= 16. {
            "app-32.png"
        } else {
            "app-128.png"
        },
        size,
    )
}

// 在滚动区域外绘制，避免指示条随内容一起滚动或参与子项索引。
pub fn scroll_hint(handle: &gpui::ScrollHandle, p: Theme) -> impl IntoElement + use<> {
    let handle = handle.clone();
    gpui::canvas(
        |_, _, _| (),
        move |_, _, window, _| paint_scroll_hint(&handle, p, window),
    )
    .absolute()
    .inset_0()
}

/// 与 `scroll_hint` 外观相同，但只在滚动时短暂显示。
pub fn scroll_flash(
    id: &'static str,
    handle: &gpui::ScrollHandle,
    p: Theme,
) -> impl IntoElement + use<> {
    let handle = handle.clone();
    gpui::canvas(
        move |_, window, cx| window.use_keyed_state(id, cx, |_, _| ScrollReveal::default()),
        move |_, reveal, window, cx| {
            let top = -f32::from(handle.offset().y);
            if reveal.update(cx, |state, cx| state.track(top, cx)) {
                paint_scroll_hint(&handle, p, window);
            }
        },
    )
    .absolute()
    .inset_0()
}

/// 记录上次滚动位置；位置变化后保持可见一小段时间，再通知所属视图重绘。
#[derive(Default)]
pub(crate) struct ScrollReveal {
    position: Option<f32>,
    hide: Option<gpui::Task<()>>,
}

impl ScrollReveal {
    const VISIBLE: std::time::Duration = std::time::Duration::from_millis(900);

    /// 在绘制时调用，返回当前是否应显示。首次出现只记录位置，不算滚动。
    pub(crate) fn track(&mut self, position: f32, cx: &mut gpui::Context<Self>) -> bool {
        if self
            .position
            .replace(position)
            .is_some_and(|last| (last - position).abs() >= 0.5)
        {
            self.hide = Some(cx.spawn(async move |state, cx| {
                cx.background_executor().timer(Self::VISIBLE).await;
                let _ = state.update(cx, |state, cx| {
                    state.hide = None;
                    cx.notify();
                });
            }));
        }
        self.hide.is_some()
    }
}

fn paint_scroll_hint(handle: &gpui::ScrollHandle, p: Theme, window: &mut gpui::Window) {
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
}
