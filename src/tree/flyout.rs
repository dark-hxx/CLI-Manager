use super::*;
use gpui::{
    Anchor, AnyElement, App, Entity, Pixels, ScrollHandle, Task, Window, anchored, deferred, point,
};
use std::time::Duration;

#[derive(IntoElement)]
pub(super) struct CompactList {
    pub workspace: Entity<Workspace>,
    pub theme: Theme,
}

#[derive(Default)]
pub(super) struct FolderHover {
    folder: Option<u64>,
    over_panel: bool,
    close: Option<Task<()>>,
}

impl FolderHover {
    fn enter(&mut self, id: u64, panel: bool) -> bool {
        let changed = self.folder != Some(id);
        if panel && changed {
            // 刚切到另一个按钮时，旧浮层可能还有一帧的进入事件。
            return false;
        }
        self.close = None;
        self.folder = Some(id);
        self.over_panel = panel;
        changed
    }

    fn contains(&self, id: u64, panel: bool) -> bool {
        self.folder == Some(id) && self.over_panel == panel
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        if self.folder.is_some() {
            *self = Self::default();
            cx.notify();
        }
    }

    pub(super) fn listener(
        state: &Entity<Self>,
        id: u64,
        panel: bool,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        let state = state.clone();
        move |inside, _, cx| {
            state.update(cx, |hover, cx| {
                if *inside {
                    if hover.enter(id, panel) {
                        cx.notify();
                    }
                } else if hover.contains(id, panel) {
                    // 穿过按钮和浮层之间的间隙时，进入任一侧都取消关闭。
                    hover.close = Some(cx.spawn(async move |state, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(150))
                            .await;
                        let _ = state.update(cx, |hover, cx| {
                            if hover.contains(id, panel) {
                                hover.dismiss(cx);
                            }
                        });
                    }));
                }
            });
        }
    }
}

#[test]
fn crossing_the_gap_and_switching_folders_ignore_stale_hover_events() {
    let mut hover = FolderHover::default();
    assert!(hover.enter(1, false));
    assert!(!hover.enter(1, true));
    assert!(!hover.contains(1, false));
    assert!(hover.contains(1, true));
    assert!(hover.enter(2, false));
    assert!(!hover.enter(1, true));
    assert!(!hover.contains(1, true));
    assert!(hover.contains(2, false));
}

#[test]
fn flyout_follows_nested_order_ignoring_collapse_but_respecting_open_filter() {
    let mut prefs = Settings::default();
    let root = prefs.create_folder("Root".into(), None).unwrap();
    let empty = prefs.create_folder("Empty".into(), Some(root)).unwrap();
    let nested = prefs.create_folder("Nested".into(), Some(root)).unwrap();
    let a = prefs.select("A".into());
    let b = prefs.select("B".into());
    let outside = prefs.select("Outside".into());
    prefs.move_node(a, Some(nested), None).unwrap();
    prefs.move_node(b, Some(root), Some(empty)).unwrap();
    prefs.project_mut(a).unwrap().pinned = true;
    prefs.project_mut(outside).unwrap().pinned = true;
    prefs.folder_mut(root).unwrap().collapsed = true;
    prefs.folder_mut(nested).unwrap().collapsed = true;
    let selected = HashSet::from([a]);
    let all = filtered_rows(&prefs, &selected, None, Some(root));
    assert!(all.pins.is_empty());
    assert_eq!(
        all.main
            .iter()
            .map(|row| (row.node, row.level))
            .collect::<Vec<_>>(),
        [(b, 0), (empty, 0), (nested, 0), (a, 1)]
    );
    let open = filtered_rows(
        &prefs,
        &selected,
        Some(&HashSet::from([a, outside])),
        Some(root),
    );
    assert_eq!(
        open.main.iter().map(|row| row.node).collect::<Vec<_>>(),
        [nested, a]
    );
    assert_eq!((open.main[0].count, open.main[0].checked), (1, 1));
    assert!(
        filtered_rows(&prefs, &selected, None, Some(empty))
            .main
            .is_empty()
    );
    assert!(prefs.folder(root).unwrap().collapsed && prefs.folder(nested).unwrap().collapsed);
}

impl RenderOnce for CompactList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let scroll = window.use_keyed_state("compact-scroll", cx, |_, _| ScrollHandle::new());
        let scroll = scroll.read(cx).clone();
        let ui = self.workspace.read(cx);
        let filter = ui.project_filter();
        let hover = ui.tree_hover_enabled(cx).then(|| {
            window.use_keyed_state(("compact-hover", filter as usize), cx, |_, _| {
                FolderHover::default()
            })
        });
        let max_height = window.viewport_size().height * 0.60;
        self.workspace.update(cx, |ui, cx| {
            let roots: Vec<_> = ui.sidebar_rows().compact().collect();
            let list = ui
                .compact_nodes(&roots, self.theme, hover.as_ref(), cx)
                .track_scroll(&scroll);
            let panel = hover.as_ref().and_then(|state| {
                let id = state.read(cx).folder?;
                let index = roots
                    .iter()
                    .position(|node| node.folder && node.node == id)?;
                let target = scroll.bounds_for_item(index)? + scroll.offset();
                if !target.intersects(&scroll.bounds()) {
                    return None;
                }
                let right = ui.prefs.workspace_layout.sidebar_right;
                let (anchor, corner, gap) = if right {
                    (Anchor::TopRight, Anchor::TopLeft, -8.)
                } else {
                    (Anchor::TopLeft, Anchor::TopRight, 8.)
                };
                let panel = ui.folder_flyout(&roots[index], state, max_height, self.theme, cx);
                Some(deferred(
                    anchored()
                        .anchor(anchor)
                        .attach(target, corner)
                        .offset(point(px(gap), px(0.)))
                        .snap_to_window_with_margin(px(6.))
                        .child(panel),
                ))
            });
            col().flex_1().min_h_0().child(list).children(panel)
        })
    }
}

impl Workspace {
    fn folder_flyout(
        &self,
        folder: &TreeRow,
        hover: &Entity<FolderHover>,
        max_height: Pixels,
        p: Theme,
        cx: &Context<Self>,
    ) -> AnyElement {
        let id = folder.node;
        let open = (self.project_filter() == ProjectFilter::Open)
            .then(|| self.tabs.iter().map(|tab| tab.project).collect());
        let children = filtered_rows(&self.prefs, &self.selected, open.as_ref(), Some(id)).main;
        let outside = hover.clone();
        p.floating_menu(("folder-flyout", id))
            .w(px(248.))
            .max_h(max_height)
            .overflow_y_scroll()
            .on_hover(FolderHover::listener(hover, id, true))
            .on_mouse_down_out(move |_, _, cx| outside.update(cx, FolderHover::dismiss))
            .child(
                text(folder.name, 11., p.sub)
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .px(px(8.))
                    .py(px(4.))
                    .truncate(),
            )
            .when(children.is_empty(), |el| {
                el.child(
                    text(self.t("空目录", "Empty folder"), 11., p.muted)
                        .px(px(8.))
                        .py(px(4.)),
                )
            })
            .children(children.iter().map(|child| {
                let node = child.node;
                let selected = !child.folder
                    && (child.checked > 0
                        || (self.page == Page::Desk && self.project_id() == Some(node)));
                let count = self.tree_count(child);
                row()
                    .id(("flyout-node", node))
                    .flex_none()
                    .h(px(28.))
                    .pl(px(8. + child.level.min(10) as f32 * 12.))
                    .pr(px(8.))
                    .gap(px(6.))
                    .rounded(px(8.))
                    .when(selected, |el| el.bg(rgb(p.active)))
                    .child(node_icon(
                        child.folder,
                        child.color,
                        child.icon,
                        child.tool,
                        p,
                    ))
                    .child(
                        text(
                            child.name,
                            if child.folder { 11. } else { 12. },
                            if child.folder { p.sub } else { p.text },
                        )
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                    )
                    .when(
                        !child.folder && count > 0 && self.prefs.appearance.counts,
                        |el| el.child(count_chip(count, Some(p.green), p)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |ui, event: &MouseDownEvent, _, cx| {
                            ui.popup(node, event.position, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .when(!child.folder, |el| {
                        let hover = hover.clone();
                        el.cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .tooltip(p.tree_tip(child.name))
                            .on_click(cx.listener(move |ui, e: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if e.modifiers().control {
                                    ui.select_for_batch(node, cx);
                                } else if e.click_count() == 2 {
                                    hover.update(cx, FolderHover::dismiss);
                                    ui.open_terminal(node, cx);
                                } else {
                                    ui.choose(node, cx);
                                }
                            }))
                    })
            }))
            .into_any_element()
    }
}
