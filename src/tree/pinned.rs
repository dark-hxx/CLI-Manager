use super::*;
use gpui::{AnyElement, App, ScrollHandle, Window, relative};

#[derive(Default)]
struct PinnedState {
    collapsed: bool,
    scroll: ScrollHandle,
}

#[derive(IntoElement)]
pub(super) struct PinnedProjects {
    pub entries: Vec<AnyElement>,
    pub title: &'static str,
    pub counts: bool,
    pub dense: bool,
    pub inset: f32,
    pub theme: Theme,
}

impl RenderOnce for PinnedProjects {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state("pinned-projects", cx, |_, _| PinnedState::default());
        let collapsed = state.read(cx).collapsed;
        let scroll = state.read(cx).scroll.clone();
        let p = self.theme;
        let count = self.entries.len();
        let header = row()
            .id("pinned-heading")
            .flex_none()
            .h(px(29.))
            .gap(px(6.))
            .px(px(8.))
            .rounded(px(8.))
            .bg(rgb(mix(p.panel, p.nav, 58)))
            .hover(move |s| s.bg(rgb(p.hover)))
            .cursor_pointer()
            .child(p.tree_icon(if collapsed { CHEVRON } else { DOWN }, 12., p.muted))
            .child(p.tree_icon(PIN, 15., p.primary))
            .child(
                text(self.title, if self.dense { 11. } else { 12. }, p.sub)
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .flex_1()
                    .truncate(),
            )
            .when(self.counts, |el| el.child(count_chip(count, None, p)))
            .on_click(move |_, _, cx| {
                state.update(cx, |state, cx| {
                    state.collapsed = !state.collapsed;
                    cx.notify();
                });
            });
        // 上限相对于扣除工具、筛选和批量操作后的列表区，少量置顶项按实际高度收缩。
        col()
            .relative()
            .flex_none()
            .min_h_0()
            .max_h(relative(0.30))
            .child(
                col()
                    .id("pinned-project-list")
                    .min_h_0()
                    .track_scroll(&scroll)
                    .overflow_y_scroll()
                    .px(px(self.inset))
                    .pt(px(if self.dense { 2. } else { 4. }))
                    .child(header)
                    .when(!collapsed, |list| list.children(self.entries)),
            )
            .child(scroll_flash("pinned-scrollbar", &scroll, p))
    }
}

#[test]
fn pin_shortcuts_keep_main_indices_counts_and_filtered_order() {
    let mut prefs = Settings::default();
    let folder = prefs.create_folder("Root".into(), None).unwrap();
    let plain = prefs.select("Plain".into());
    let nested = prefs.select("Nested".into());
    let root = prefs.select("Pinned".into());
    prefs.move_node(nested, Some(folder), None).unwrap();
    prefs.project_mut(nested).unwrap().pinned = true;
    prefs.project_mut(root).unwrap().pinned = true;
    let selected = HashSet::from([nested]);
    let split = rows(&prefs, &selected);
    assert_eq!(
        split.main.iter().map(|n| n.node).collect::<Vec<_>>(),
        [folder, nested, plain, root]
    );
    assert_eq!(
        split.pins.iter().map(|n| n.node).collect::<Vec<_>>(),
        [root, nested]
    );
    assert_eq!((split.main[0].count, split.main[0].checked), (1, 1));
    assert_eq!((split.main[1].level, split.pins[1].level), (1, 0));
    assert_eq!(
        split.compact().map(|n| n.node).collect::<Vec<_>>(),
        [root, nested, folder, plain]
    );
    let only = rows(&prefs, &selected).pinned_only();
    assert!(only.pins.is_empty());
    assert_eq!(
        only.compact().map(|n| n.node).collect::<Vec<_>>(),
        [root, nested]
    );
    let open = filtered_rows(
        &prefs,
        &selected,
        Some(&HashSet::from([nested, plain])),
        None,
    );
    assert_eq!(
        open.pins.iter().map(|n| n.node).collect::<Vec<_>>(),
        [nested]
    );
    assert_eq!(
        open.main.iter().map(|n| n.node).collect::<Vec<_>>(),
        [folder, nested, plain]
    );
}
