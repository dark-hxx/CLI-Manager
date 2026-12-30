//! 侧栏分节头、树行壳体与行内状态胶囊的共享原语。
//! 已置顶、本机与远程主机共用同一套几何、圆角、配色与悬停槽位。
use super::{
    sidebar::{RowLayout, TreeMetrics, count_chip},
    *,
};
use gpui::{ElementId, Stateful};

pub(crate) fn sidebar_base(light: bool, p: Theme) -> u32 {
    if light { p.panel } else { p.rail }
}

/// 统一可折叠分节头：`[折叠箭头] [分节图标] [Semibold 标题] [可选计数胶囊]`。
/// 只调用一次 `.hover()`，调用方不得再叠加 `.hover()`。
#[allow(clippy::too_many_arguments)]
pub(super) fn section_header(
    id: impl Into<ElementId>,
    collapsed: bool,
    glyph: impl IntoElement,
    title: &str,
    count: Option<(usize, Option<u32>)>,
    dense: bool,
    inset: f32,
    p: Theme,
) -> Stateful<Div> {
    let light = p.light_surface();
    let base = sidebar_base(light, p);
    let fill = mix(base, p.nav, if light { 58 } else { 24 });
    row()
        .id(id)
        .flex_none()
        .h(px(if dense { 26. } else { 28. }))
        .mx(px(inset))
        .px(px(8.))
        .gap(px(6.))
        .rounded(px(8.))
        .bg(rgb(fill))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(p.hover)))
        .active(move |s| s.bg(rgb(p.pressed)))
        .child(p.tree_icon(if collapsed { CHEVRON } else { DOWN }, 12., p.muted))
        .child(glyph)
        .child(
            text(title, if dense { 11. } else { 12. }, p.sub)
                .font_weight(FontWeight::SEMIBOLD)
                .flex_1()
                .min_w_0()
                .truncate(),
        )
        .when_some(count, |el, (n, status)| el.child(count_chip(n, status, p)))
}

#[derive(Clone, Copy)]
pub(crate) struct RowShellSpec {
    pub container: bool,
    pub open: bool,
    pub highlight: bool,
    pub dense: bool,
    pub light: bool,
    pub height: f32,
    pub gap: f32,
    pub end: f32,
    pub layout: RowLayout,
}

impl RowShellSpec {
    pub(crate) fn new(
        container: bool,
        open: bool,
        highlight: bool,
        dense: bool,
        light: bool,
        metrics: &TreeMetrics,
        layout: RowLayout,
    ) -> Self {
        Self {
            container,
            open,
            highlight,
            dense,
            light,
            height: metrics.height,
            gap: metrics.gap,
            end: metrics.end,
            layout,
        }
    }
}

/// 统一树行壳体：容器行（本机目录 / 远程主机）与叶子项目行（本机项目 / 远程项目）共用。
/// 只调用一次 `.hover()`，调用方不得再叠加 `.hover()`。
pub(crate) fn tree_row_shell(
    id: impl Into<ElementId>,
    spec: RowShellSpec,
    p: Theme,
) -> Stateful<Div> {
    let base = sidebar_base(spec.light, p);
    let hover = if spec.highlight {
        mix(base, p.accent, if spec.light { 15 } else { 17 })
    } else {
        mix(base, p.nav, if spec.light { 62 } else { 26 })
    };
    row()
        .id(id)
        .relative()
        .group("node")
        .flex_none()
        .h(px(spec.height))
        .mb(px(TreeMetrics::row_spacing(spec.dense, spec.container)))
        .ml(px(spec.layout.margin))
        .pl(px(spec.layout.padding))
        .pr(px(spec.end))
        .gap(px(spec.gap))
        .rounded(px(8.))
        .border_1()
        .border_color(gpui::transparent_black())
        .cursor_pointer()
        .when(spec.container && spec.open && !spec.highlight, |el| {
            if spec.light {
                el.bg(rgb(p.rail))
                    .border_color(rgb(mix(p.rail, p.line, 18)))
            } else {
                el.bg(rgb(mix(base, p.nav, 28)))
                    .border_color(rgb(mix(base, p.line, 12)))
            }
        })
        .when(
            spec.container && !spec.open && !spec.light && !spec.highlight,
            |el| el.bg(rgb(mix(base, p.nav, 18))),
        )
        .when(spec.highlight, |el| {
            let tint = if spec.light { p.primary } else { p.accent };
            el.bg(rgb(mix(base, tint, if spec.container { 16 } else { 12 })))
                .when(spec.container, |el| {
                    el.border_color(rgb(mix(base, tint, 36)))
                })
        })
        .hover(move |style| style.bg(rgb(hover)))
        .active(move |style| style.bg(rgb(p.pressed)))
}

/// 统一行内小胶囊（本机供应商徽章、远程主机 OS 徽章共用）。
pub(super) fn row_chip(
    id: impl Into<ElementId>,
    max_w: Option<f32>,
    icon_only: bool,
    light: bool,
    p: Theme,
) -> Stateful<Div> {
    let base = sidebar_base(light, p);
    row()
        .id(id)
        .flex_none()
        .h(px(15.))
        .when_some(max_w, |el, w| el.max_w(px(w)))
        .px(px(if icon_only { 3. } else { 4. }))
        .gap(px(2.))
        .rounded_full()
        .border_1()
        .border_color(rgb(if light { p.line } else { p.active }))
        .bg(rgb(mix(base, p.nav, if light { 38 } else { 14 })))
}

/// 行尾静默状态槽，悬停时自动隐去以让位给 `quick_action_slot`。
pub(super) fn quiet_status_slot(hover_actions: bool) -> Div {
    row()
        .flex_none()
        .justify_end()
        .gap(px(2.))
        .w(px(TreeMetrics::ACTIONS))
        .when(hover_actions, |el| {
            el.group_hover("node", |style| style.invisible())
        })
}

/// 行尾悬浮快捷操作槽，覆盖在 `quiet_status_slot` 上方。
pub(super) fn quick_action_slot(end: f32) -> Div {
    row()
        .absolute()
        .right(px(end))
        .gap(px(1.))
        .invisible()
        .group_hover("node", |s| s.visible())
}
