use crate::{
    model::{Provider, Tool},
    style::*,
    workspace::Workspace,
};
use gpui::{DragMoveEvent, Render, ScrollStrategy, Window, anchored, point, prelude::*, px, rgb};

#[derive(Clone)]
pub(super) struct ProviderDrag {
    pub id: u64,
    pub index: usize,
    pub name: String,
    pub theme: Theme,
}

impl Render for ProviderDrag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        anchored()
            .position(window.mouse_position())
            .offset(point(px(14.), px(22.)))
            .child(
                row()
                    .gap(px(7.))
                    .h(px(32.))
                    .px(px(11.))
                    .rounded_md()
                    .shadow_md()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.accent))
                    .child(icon(super::GRIP, 14., p.muted))
                    .child(text(&self.name, 13., p.text).max_w(px(180.)).truncate()),
            )
    }
}

// Only rotate slots belonging to this CLI. IDs, bindings and the other CLI's order stay intact.
fn reorder(items: &mut [Provider], tool: Tool, source: u64, target: u64) -> Option<usize> {
    if source == target {
        return None;
    }
    let slots: Vec<_> = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.tool == tool)
        .map(|(index, _)| index)
        .collect();
    let from = slots.iter().position(|&i| items[i].id == source)?;
    let to = slots.iter().position(|&i| items[i].id == target)?;
    if from < to {
        for i in from..to {
            items.swap(slots[i], slots[i + 1]);
        }
    } else {
        for i in (to..from).rev() {
            items.swap(slots[i], slots[i + 1]);
        }
    }
    Some(to)
}

impl Workspace {
    pub(super) fn move_provider(&mut self, source: u64, target: u64, cx: &mut Context<Self>) {
        if !self.in_catalog() || self.catalog.detail.is_some() {
            return;
        }
        if !self.catalog.search.query.trim().is_empty() {
            self.show(
                self.t("请先清除搜索再排序", "Clear search before reordering"),
                cx,
            );
            return;
        }
        if source == target || !self.provider_writable(cx) {
            return;
        }
        if let Some(index) = reorder(
            &mut self.prefs.providers,
            self.provider_tool,
            source,
            target,
        ) {
            self.catalog.focused = Some(source);
            self.catalog
                .scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
            self.save_provider_change(
                self.t("供应商排序已保存", "Provider order saved")
                    .to_owned(),
                cx,
            );
            cx.notify();
        }
    }

    pub(super) fn scroll_provider_drag(
        &mut self,
        event: &DragMoveEvent<ProviderDrag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        if !event.bounds.contains(&pos) {
            return;
        }
        let step = if pos.y < event.bounds.top() + px(18.) {
            12.
        } else if pos.y > event.bounds.bottom() - px(18.) {
            -12.
        } else {
            return;
        };
        let scroll = self.catalog.scroll.0.borrow().base_handle.clone();
        let offset = scroll.offset();
        scroll.set_offset(point(offset.x, offset.y + px(step)));
        cx.notify();
    }
}

#[test]
fn provider_order_round_trips_without_rebinding_or_moving_other_clis() -> anyhow::Result<()> {
    use crate::model::Settings;
    use Tool::{Claude, Codex};

    let dir = tempfile::tempdir()?;
    let mut prefs = Settings::default();
    for tool in [Codex, Claude, Codex, Claude, Codex] {
        let id = prefs.allocate();
        prefs.providers.push(Provider {
            id,
            tool,
            name: format!("entry-{id}"),
            target: if tool == Claude {
                format!(r"C:\test\settings-{id}.json")
            } else {
                format!("local-{id}")
            },
            managed: None,
        });
    }
    let project = prefs.select(dir.path().to_owned());
    assert!(prefs.bind(project, Codex, Some(1)));
    assert!(prefs.bind(project, Claude, Some(4)));
    assert!(prefs.set_provider_enabled(5, false));
    let ids = |items: &[Provider]| items.iter().map(|item| item.id).collect::<Vec<_>>();
    let items = &mut prefs.providers;
    assert_eq!(reorder(items, Codex, 1, 1), None);
    assert_eq!(reorder(items, Codex, 1, 4), None);
    assert_eq!(reorder(items, Codex, 0, 3), None);
    assert_eq!(ids(items), [1, 2, 3, 4, 5]);
    assert_eq!(reorder(items, Codex, 1, 5), Some(2));
    assert_eq!(ids(items), [3, 2, 5, 4, 1]);
    assert_eq!(reorder(items, Codex, 5, 3), Some(0));
    let path = dir.path().join("workspace.json");
    prefs.save(&path)?;
    let restored = Settings::load(&path)?;
    assert_eq!(ids(&restored.providers), [5, 2, 3, 4, 1]);
    assert!(!restored.provider_enabled(5));
    assert!(restored.provider_enabled(1));
    let project = restored.project(project).unwrap();
    assert_eq!(project.provider(Codex), Some(1));
    assert_eq!(project.provider(Claude), Some(4));
    Ok(())
}
