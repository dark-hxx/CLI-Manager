use super::{Pin, TreeMetrics, TreeRow, node_icon};
use crate::{model::Settings, style::*, workspace::Workspace};
use gpui::{
    Div, DragMoveEvent, Entity, Pixels, Point, Render, WeakEntity, Window, prelude::*, px, rgb,
};

#[derive(Clone)]
pub(super) struct DragNode {
    pub id: u64,
    pub folder: bool,
    pub icon: Option<String>,
    pub color: Option<u32>,
    pub tool: Option<crate::model::Tool>,
    pub name: String,
    pub theme: Theme,
}

impl Render for DragNode {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        let preview = row()
            .gap(px(8.))
            .h(px(32.))
            .px(px(12.))
            .rounded(px(12.))
            .shadow_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.nav))
            .child(node_icon(
                self.folder,
                self.color,
                self.icon.as_deref(),
                self.tool,
                p,
            ))
            .child(
                text(&self.name, 12., p.text)
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .max_w(px(177.))
                    .truncate(),
            );
        // 避开光标所在的行，让目标名称和插入线始终可见。
        gpui::anchored()
            .position(window.mouse_position())
            .offset(gpui::point(px(15.), px(20.)))
            .child(preview)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Zone {
    Before,
    Inside,
    After,
}

pub struct DropHint {
    preview: WeakEntity<DragNode>,
    pub(super) destination: Option<DropTarget>,
}

impl DropHint {
    pub(super) fn new(preview: &Entity<DragNode>) -> Self {
        Self {
            preview: preview.downgrade(),
            destination: None,
        }
    }

    // GPUI 0.3 没有公开当前拖动物的类型。仅树项 on_drag 会创建这个预览，
    // 在树外松手即使没触发 on_drop，预览释放后也不能沿用上一次的落点。
    pub(super) fn current(hint: Option<&Self>, has_drag: bool) -> Option<&Self> {
        hint.filter(|drag| has_drag && drag.preview.is_upgradable())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct DropTarget {
    pub(super) target: Option<u64>,
    pub(super) zone: Zone,
}

fn zone(folder: bool, y: f32) -> Zone {
    if folder && (0.24..0.76).contains(&y) {
        Zone::Inside
    } else if y < 0.5 {
        Zone::Before
    } else {
        Zone::After
    }
}

impl DropTarget {
    fn for_row(item: &TreeRow, y: f32) -> Option<Self> {
        (item.pin != Pin::Shortcut).then(|| Self {
            target: Some(item.node),
            zone: zone(item.folder, y),
        })
    }

    // A lower-edge drop belongs to the target's parent, not to its first visible child.
    fn position(self, prefs: &Settings) -> (Option<u64>, Option<u64>) {
        let Some(id) = self.target else {
            return (None, None);
        };
        if self.zone == Zone::Inside {
            return (Some(id), None);
        }
        let parent = if let Some(folder) = prefs.folder(id) {
            folder.parent
        } else {
            prefs.project(id).and_then(|p| p.parent)
        };
        let before = if self.zone == Zone::Before {
            Some(id)
        } else {
            prefs
                .child_ids(parent)
                .into_iter()
                .skip_while(|&n| n != id)
                .nth(1)
        };
        (parent, before)
    }
}

impl Workspace {
    fn hit_tree(&self, point: Point<Pixels>) -> Option<DropTarget> {
        let scroll = &self.project_scroll;
        if !scroll.bounds().contains(&point) {
            return None;
        }
        let y = point.y - scroll.offset().y;
        let tree = self.project_rows();
        for index in scroll.top_item()..=scroll.bottom_item() {
            let Some(item) = tree.get(index) else { break };
            let Some(bounds) = scroll.bounds_for_item(index) else {
                continue;
            };
            let spacing = TreeMetrics::row_spacing(self.prefs.appearance.dense, item.folder);
            if y < bounds.top() || y >= bounds.bottom() + px(spacing) {
                continue;
            }
            return DropTarget::for_row(
                item,
                f32::from(y - bounds.top()) / f32::from(bounds.size.height),
            );
        }
        Some(DropTarget {
            target: None,
            zone: Zone::After,
        })
    }

    pub(super) fn tree_drag_move(
        &mut self,
        event: &DragMoveEvent<DragNode>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        let next = self.hit_tree(pos);
        let Some(drag) = self.tree_drop.as_mut() else {
            return;
        };
        if drag.destination != next {
            drag.destination = next;
            cx.notify();
        }
        if event.bounds.contains(&pos) {
            let offset = self.project_scroll.offset();
            let step = if pos.y < event.bounds.top() + px(18.) {
                -12.
            } else if pos.y > event.bounds.bottom() - px(18.) {
                12.
            } else {
                return;
            };
            self.project_scroll.set_offset(Point {
                x: offset.x,
                y: offset.y - px(step),
            });
            cx.notify();
        }
    }

    pub(super) fn tree_drop(
        &mut self,
        drag: &DragNode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = self.hit_tree(window.mouse_position());
        self.tree_drop = None;
        cx.notify();
        if let Some(hint) = target
            && hint.target != Some(drag.id)
        {
            self.move_tree_node(drag.id, hint, cx);
        }
    }

    pub(super) fn drop_root(&mut self, drag: &DragNode, _: &mut Window, cx: &mut Context<Self>) {
        self.tree_drop = None;
        self.move_tree_node(
            drag.id,
            DropTarget {
                target: None,
                zone: Zone::After,
            },
            cx,
        );
    }

    fn move_tree_node(&mut self, id: u64, hint: DropTarget, cx: &mut Context<Self>) {
        let (parent, before) = hint.position(&self.prefs);
        if let Err(e) = self.prefs.move_node(id, parent, before) {
            self.show(e.to_string(), cx);
            return;
        }
        if let Some(p) = self.prefs.project_mut(id) {
            p.pinned = false;
        }
        self.preferences.local_collapsed = false;
        self.prefs.expand_ancestors(parent);
        if let Some(pos) = self
            .project_rows()
            .iter()
            .position(|n: &TreeRow| n.node == id)
        {
            self.project_scroll.scroll_to_item(pos);
        }
        self.save();
        cx.notify();
    }
}

pub(super) fn insertion_line(p: Theme, after: bool, indent: f32) -> Div {
    gpui::div()
        .absolute()
        .left(px(indent))
        .right(px(4.))
        .h(px(2.))
        .bg(rgb(p.accent))
        .when(after, |e| e.bottom_0())
        .when(!after, |e| e.top_0())
}

#[test]
fn unrelated_drag_cannot_reuse_a_released_tree_preview_or_its_target() {
    assert!(DropHint::current(None, true).is_none());
    let released = DropHint {
        preview: WeakEntity::new_invalid(),
        destination: Some(DropTarget {
            target: Some(42),
            zone: Zone::Before,
        }),
    };
    assert!(DropHint::current(Some(&released), false).is_none());
    assert!(DropHint::current(Some(&released), true).is_none());
}

#[test]
fn drop_edges_and_middle_resolve_to_distinct_levels() {
    let mut settings = Settings::default();
    let a = settings.create_folder("A".into(), None).unwrap();
    let b = settings.create_folder("B".into(), None).unwrap();
    let child = settings.create_folder("Child".into(), Some(a)).unwrap();
    let hit = |y| {
        DropTarget {
            target: Some(a),
            zone: zone(true, y),
        }
        .position(&settings)
    };
    assert_eq!(hit(0.1), (None, Some(a)));
    assert_eq!(hit(0.5), (Some(a), None));
    assert_eq!(hit(0.8), (None, Some(b)));
    assert_eq!(hit(1.03), (None, Some(b)));
    assert_eq!(
        DropTarget {
            target: Some(child),
            zone: Zone::After
        }
        .position(&settings),
        (Some(a), None)
    );
    assert_eq!(zone(false, 0.45), Zone::Before);
}

#[test]
fn pin_shortcuts_cannot_redirect_drops_away_from_the_original_siblings() {
    let mut prefs = Settings::default();
    let folder = prefs.create_folder("Group".into(), None).unwrap();
    let pin = prefs.select("Pinned".into());
    let sibling = prefs.select("Sibling".into());
    prefs.move_node(pin, Some(folder), None).unwrap();
    prefs.move_node(sibling, Some(folder), None).unwrap();
    prefs.project_mut(pin).unwrap().pinned = true;
    let tree = super::rows(&prefs, &Default::default());
    assert_eq!(DropTarget::for_row(&tree.pins[0], 0.9), None);
    let before = DropTarget::for_row(&tree.main[1], 0.1).unwrap();
    let after = DropTarget::for_row(&tree.main[1], 0.9).unwrap();
    assert_eq!(before.position(&prefs), (Some(folder), Some(pin)));
    assert_eq!(after.position(&prefs), (Some(folder), Some(sibling)));
}
