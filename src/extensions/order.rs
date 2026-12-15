//! Order only the visible slots. Filtered-out entries and CLI selections stay put.
use super::{Library, Page, Section, Workspace};
use crate::style::*;
use gpui::{Div, DragMoveEvent, Render, Window, anchored, point, prelude::*, px, rgb};
use std::{collections::BTreeSet, path::PathBuf};

const GRIP: &str = "M8 5h.1 M16 5h.1 M8 12h.1 M16 12h.1 M8 19h.1 M16 19h.1";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Item {
    Mcp(String),
    Skill(PathBuf),
}

impl Item {
    fn title(&self) -> String {
        match self {
            Self::Mcp(name) => name.clone(),
            Self::Skill(path) => crate::model::folder_name(path),
        }
    }
}

impl Library {
    pub(super) fn mcp_names(&self) -> Vec<&String> {
        let mut names: Vec<_> = self.order.iter().collect();
        let ranked: BTreeSet<_> = names.iter().copied().collect();
        names.extend(self.mcp.servers.keys().filter(|n| !ranked.contains(*n)));
        names
    }

    pub(super) fn visible(&self, skills: bool, query: &str) -> Vec<Item> {
        if skills {
            return self
                .skills
                .iter()
                .filter(|dir| {
                    query.is_empty()
                        || dir.to_string_lossy().to_lowercase().contains(query)
                        || self.records.search(dir).to_lowercase().contains(query)
                })
                .cloned()
                .map(Item::Skill)
                .collect();
        }
        self.mcp_names()
            .into_iter()
            .filter(|name| {
                let server = &self.mcp.servers[*name];
                query.is_empty()
                    || name.to_lowercase().contains(query)
                    || server.command.to_lowercase().contains(query)
                    || server.args.iter().any(|a| a.to_lowercase().contains(query))
                    || query == "stdio"
                    || if self.imported.contains(*name) {
                        matches!(query, "json" | "导入" | "import")
                    } else {
                        matches!(query, "本地" | "local")
                    }
            })
            .cloned()
            .map(Item::Mcp)
            .collect()
    }

    fn reorder(&mut self, skills: bool, query: &str, from: &Item, to: &Item) -> bool {
        if from == to {
            return false;
        }
        let mut subset = self.visible(skills, query);
        let Some(a) = subset.iter().position(|it| it == from) else {
            return false;
        };
        let Some(b) = subset.iter().position(|it| it == to) else {
            return false;
        };
        let mut all = self.visible(skills, "");
        let slots = all
            .iter()
            .enumerate()
            .filter_map(|(idx, it)| subset.contains(it).then_some(idx))
            .collect::<Vec<_>>();
        let item = subset.remove(a);
        subset.insert(b, item);
        for (idx, value) in slots.into_iter().zip(subset) {
            all[idx] = value;
        }
        if skills {
            self.skills = all
                .into_iter()
                .filter_map(|item| match item {
                    Item::Skill(path) => Some(path),
                    _ => None,
                })
                .collect();
        } else {
            self.order = all
                .into_iter()
                .filter_map(|item| match item {
                    Item::Mcp(key) => Some(key),
                    _ => None,
                })
                .collect();
        }
        true
    }
}

#[derive(Clone)]
pub(super) struct Drag {
    item: Item,
    index: usize,
    epoch: u64,
    theme: Theme,
}

impl Render for Drag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        anchored()
            .position(window.mouse_position())
            .offset(point(px(14.), px(19.)))
            .child(
                row()
                    .gap(px(7.))
                    .h(px(32.))
                    .px(px(10.))
                    .rounded_md()
                    .shadow_md()
                    .border_1()
                    .border_color(rgb(p.accent))
                    .bg(rgb(p.panel))
                    .child(bold_icon(GRIP, 16., p.muted))
                    .child(
                        text(self.item.title(), 13., p.text)
                            .max_w(px(205.))
                            .truncate(),
                    ),
            )
    }
}

impl Workspace {
    pub(super) fn ordered_entry(
        &self,
        item: Item,
        index: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let selected = self.extensions.selected.as_ref() == Some(&item);
        let key = match &item {
            Item::Mcp(name) => format!("mcp-row-{name}"),
            Item::Skill(dir) => format!("skill-row-{}", dir.display()),
        };
        col()
            .id(key)
            .flex_none()
            .gap(px(8.))
            .px(px(10.))
            .py(px(9.))
            .border_1()
            .border_color(rgb(if selected { p.accent } else { p.line }))
            .rounded_lg()
            .bg(rgb(p.panel))
            .hover(move |s| s.bg(rgb(p.rail)))
            .drag_over::<Drag>(move |s, drag, _, _| {
                if drag.index == index {
                    return s;
                }
                let s = s.bg(rgb(p.active)).border_color(rgb(p.accent));
                if drag.index < index {
                    s.border_b_2()
                } else {
                    s.border_t_2()
                }
            })
            .on_drop(cx.listener(move |ui, drag: &Drag, _, cx| {
                if drag.epoch == ui.extensions.epoch {
                    ui.move_entry(&drag.item, &item, cx);
                }
            }))
    }

    pub(super) fn grip(
        &self,
        item: Item,
        index: usize,
        count: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let active = self.extensions.selected.as_ref() == Some(&item);
        let drag = Drag {
            item: item.clone(),
            index,
            epoch: self.extensions.epoch,
            theme: p,
        };
        row()
            .id(("resource-handle", index))
            .flex_none()
            .w(px(22.))
            .h(px(30.))
            .justify_center()
            .rounded_md()
            .child(bold_icon(
                GRIP,
                17.,
                if active { p.accent } else { p.muted },
            ))
            .when(count < 2, |el| el.opacity(0.3))
            .when(count > 1, |el| {
                el.cursor(gpui::CursorStyle::OpenHand)
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .when(!cx.has_active_drag(), |el| {
                        el.tooltip(p.tip(self.t(
                            "拖动排序 · 点选后 Alt+↑/↓",
                            "Drag to sort · Click then Alt+↑/↓",
                        )))
                    })
                    .on_click(cx.listener(move |ui, _, win, cx| {
                        win.focus(&ui.focus, cx);
                        ui.extensions.searching = false;
                        ui.preedit.clear();
                        ui.extensions.selected = (!active).then(|| item.clone());
                        cx.notify();
                    }))
                    .on_drag(drag, |drag, _, _, cx| cx.new(|_| drag.clone()))
            })
    }

    fn move_entry(&mut self, from: &Item, to: &Item, cx: &mut Context<Self>) {
        let s = &self.extensions;
        if self.page != Page::Settings
            || self.section != Section::Extensions
            || s.busy
            || self.picking
            || s.delivery.open
            || s.editor.is_some()
            || s.removing.is_some()
            || s.preview.is_some()
            || s.github.is_some()
            || s.native.review.is_some()
            || !self.provider_writable(cx)
        {
            return;
        }
        if self.prefs.extensions.reorder(
            self.extensions.skills,
            &self.extensions.search(),
            from,
            to,
        ) {
            self.extensions.selected = Some(from.clone());
            self.extensions.searching = false;
            self.preedit.clear();
            self.save_provider_change(self.t("已保存清单顺序", "List order saved").into(), cx);
            cx.notify();
        }
    }

    pub(super) fn order_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(active) = self.extensions.selected.clone() else {
            return false;
        };
        let name = key.key.as_str();
        if name == "escape" {
            self.extensions.selected = None;
            cx.notify();
            return true;
        }
        if !key.modifiers.alt
            || key.modifiers.control
            || key.modifiers.shift
            || !matches!(name, "up" | "down")
        {
            return false;
        }
        let list = self
            .prefs
            .extensions
            .visible(self.extensions.skills, &self.extensions.search());
        if let Some(i) = list.iter().position(|it| it == &active)
            && let Some(next) = i
                .checked_add_signed(if name == "up" { -1 } else { 1 })
                .and_then(|j| list.get(j))
        {
            self.move_entry(&active, next, cx);
        }
        true
    }

    pub(super) fn scroll_entry_drag(
        &mut self,
        event: &DragMoveEvent<Drag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        if !event.bounds.contains(&pos) {
            return;
        }
        let step = if pos.y < event.bounds.top() + px(20.) {
            14.
        } else if pos.y > event.bounds.bottom() - px(20.) {
            -14.
        } else {
            return;
        };
        let handle = &self.extensions.scroll;
        let offset = handle.offset();
        handle.set_offset(point(offset.x, offset.y + px(step)));
        cx.notify();
    }
}

#[test]
fn ordering_preserves_hidden_slots_and_identity_on_reload() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let mut lib = Library::default();
    for name in ["alpha", "beta", "apple"] {
        lib.mcp.servers.insert(
            name.into(),
            super::local::Server {
                command: if name == "apple" { "demo" } else { "visible" }.into(),
                args: Vec::new(),
            },
        );
        lib.skills.push(root.path().join(name));
    }
    let mcp = |s: &str| Item::Mcp(s.into());
    let skill = |s: &str| Item::Skill(root.path().join(s));
    assert!(!lib.reorder(true, "", &mcp("apple"), &skill("beta")));
    assert!(lib.reorder(false, "visible", &mcp("alpha"), &mcp("beta")));
    assert_eq!(lib.order, ["beta", "apple", "alpha"]);
    assert!(lib.reorder(false, "visible", &mcp("beta"), &mcp("alpha")));
    assert!(lib.reorder(false, "a", &mcp("apple"), &mcp("alpha")));
    assert!(!lib.reorder(false, "al", &mcp("apple"), &mcp("alpha")));
    assert!(lib.reorder(true, "", &skill("beta"), &skill("alpha")));
    lib.imported.insert("apple".into());
    lib.reorder(false, "", &mcp("apple"), &mcp("beta"));
    let mut lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert!(lib.valid());
    assert_eq!(lib.order, ["alpha", "beta", "apple"]);
    assert!(lib.imported.contains("apple"));
    assert_eq!(lib.skills[0], root.path().join("beta"));
    lib.mcp.servers.remove("beta");
    lib.change_key("beta", None);
    assert!(lib.valid());
    Ok(())
}
