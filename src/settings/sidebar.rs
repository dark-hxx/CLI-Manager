//! Keep the order and visibility of the two card lists independent of the rail.
mod cards;

use super::appearance::Appearance;
use crate::{style::*, workspace::Workspace};
use gpui::{Div, FontWeight, Render, Window, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Sidebar {
    expanded: [bool; 5],
    skin: usize,
    pub(crate) filter: bool,
    pub(crate) merged: bool,
    pub(crate) single: bool,
    pub(crate) shortcuts: [bool; 3],
    stats: Vec<(usize, bool)>,
    resources: Vec<(usize, bool)>,
}

impl Default for Sidebar {
    fn default() -> Self {
        Self {
            expanded: [true, false, false, false, false],
            skin: 1,
            filter: false,
            merged: true,
            single: true,
            shortcuts: [true; 3],
            stats: (0..3).map(|i| (i, true)).collect(),
            resources: (0..6).map(|i| (i, true)).collect(),
        }
    }
}

impl Sidebar {
    pub(super) fn valid(&self) -> bool {
        let valid = |list: &[(usize, bool)], len| {
            list.len() == len && (0..len).all(|id| list.iter().any(|x| x.0 == id))
        };
        self.skin < 6 && valid(&self.stats, 3) && valid(&self.resources, 6)
    }
    pub(super) fn needs_rates(&self) -> bool {
        self.resources
            .iter()
            .any(|&(id, on)| matches!(id, 3 | 4) && on)
    }
    pub(super) fn needs_gpu(&self) -> bool {
        self.resources.contains(&(5, true))
    }
    pub(super) fn shows_today(&self) -> bool {
        self.stats.contains(&(2, true))
    }
    pub(crate) fn shows_usage(&self) -> bool {
        self.stats.contains(&(1, true))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Stats,
    Resources,
    Rail,
}
impl Group {
    fn entries(self, a: &Appearance) -> &[(usize, bool)] {
        match self {
            Group::Stats => &a.sidebar.stats,
            Group::Resources => &a.sidebar.resources,
            Group::Rail => &a.rail,
        }
    }
    fn edit(self, a: &mut Appearance) -> &mut Vec<(usize, bool)> {
        match self {
            Group::Stats => &mut a.sidebar.stats,
            Group::Resources => &mut a.sidebar.resources,
            Group::Rail => &mut a.rail,
        }
    }
    fn reorder(self, a: &mut Appearance, from: usize, to: usize) {
        let list = self.edit(a);
        if let (Some(start), Some(end)) = (
            list.iter().position(|v| v.0 == from),
            list.iter().position(|v| v.0 == to),
        ) {
            let item = list.remove(start);
            list.insert(end, item);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Drag {
    group: Group,
    key: usize,
    index: usize,
    title: &'static str,
    theme: Theme,
}

const GRIP: &str = "M8 5h.1 M16 5h.1 M8 12h.1 M16 12h.1 M8 19h.1 M16 19h.1";
impl Render for Drag {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = self.theme;
        gpui::anchored()
            .position(window.mouse_position())
            .offset(gpui::point(px(12.), px(16.)))
            .child(
                row()
                    .rounded_md()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.accent))
                    .shadow_md()
                    .p(px(9.))
                    .gap(px(7.))
                    .child(bold_icon(GRIP, 16., p.muted))
                    .child(text(self.title, 13., p.text)),
            )
    }
}

impl Workspace {
    pub(super) fn sidebar_drag_scroll(
        &mut self,
        event: &gpui::DragMoveEvent<Drag>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        let bounds = event.bounds;
        if !bounds.contains(&pos) {
            return;
        }
        let dy = if pos.y < bounds.top() + px(30.) {
            16.
        } else if pos.y > bounds.bottom() - px(30.) {
            -16.
        } else {
            return;
        };
        let scroll = &self.preferences.sidebar_scroll;
        let old = scroll.offset();
        scroll.set_offset(gpui::point(old.x, old.y + px(dy)));
        cx.notify();
    }

    fn edit_sidebar(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Appearance)) {
        if self.provider_writable(cx) {
            change(&mut self.prefs.appearance);
            self.save();
            cx.notify();
        }
    }

    fn sidebar_choices(&self, skin: bool, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let (count, selected) = if skin {
            (6, a.sidebar.skin)
        } else {
            (2, usize::from(a.dense))
        };
        let cols = if width < 450. {
            1
        } else if skin && width >= 780. {
            3
        } else {
            2
        };
        let options = [
            (
                self.t("跟随终端", "Follow Terminal"),
                self.t(
                    "沿用当前终端主题生成面板颜色。",
                    "Use the current terminal colors.",
                ),
            ),
            (
                self.t("经典终端", "Classic Terminal"),
                self.t(
                    "保留黑底实时统计配色。",
                    "Black background and green accents.",
                ),
            ),
            (
                self.t("暖米纸", "Warm Paper"),
                self.t(
                    "柔和纸感底色，适合长时间查看。",
                    "Soft paper for long reading sessions.",
                ),
            ),
            (
                self.t("晨光杏", "Sunrise"),
                self.t(
                    "偏亮杏色基底，强调色更鲜明。",
                    "Bright base with strong accents.",
                ),
            ),
            (
                self.t("亚麻白", "Linen"),
                self.t(
                    "低饱和浅暖色，减少视觉压力。",
                    "Warm light, lower saturation.",
                ),
            ),
            (
                self.t("拿铁米", "Latte"),
                self.t(
                    "奶咖色面板，边界更清楚。",
                    "Cream coffee with clearer boundaries.",
                ),
            ),
        ];
        let density = [
            (
                self.t("舒适", "Comfortable"),
                self.t("默认间距，强调可读性", "Default spacing for readability"),
            ),
            (
                self.t("紧凑", "Compact"),
                self.t(
                    "减少行高与缩进，显示更多条目",
                    "Smaller rows and indents for more items",
                ),
            ),
        ];
        col()
            .gap(px(8.))
            .children((0..count).step_by(cols).map(|i| {
                row()
                    .items_stretch()
                    .gap(px(9.))
                    .children((i..i + cols).map(|id| {
                        let (title, desc) = if skin { options[id] } else { density[id] };
                        let on = id == selected;
                        col()
                            .id((if skin { "side-skin" } else { "side-density" }, id))
                            .flex_1()
                            .min_w_0()
                            .gap(px(5.))
                            .border_1()
                            .rounded_lg()
                            .p(px(12.))
                            .bg(rgb(if on { p.active } else { p.bg }))
                            .border_color(rgb(if on { p.accent } else { p.line }))
                            .cursor_pointer()
                            .hover(move |s| s.border_color(rgb(p.accent)))
                            .child(
                                row()
                                    .gap(px(4.))
                                    .child(
                                        text(title, 13., p.text)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .flex_1()
                                            .min_w_0(),
                                    )
                                    .when(skin, |el| {
                                        el.children(self.skin_colors(id).map(|c| {
                                            dot(c)
                                                .size(px(13.))
                                                .border_1()
                                                .border_color(rgb(p.line))
                                        }))
                                    })
                                    .when(on, |el| {
                                        el.child(
                                            row()
                                                .justify_center()
                                                .rounded_full()
                                                .size(px(16.))
                                                .bg(rgb(p.primary))
                                                .child(bold_icon(CHECK, 11., p.on_primary)),
                                        )
                                    }),
                            )
                            .child(text(desc, 12., p.muted).line_height(px(18.)))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_sidebar(cx, |a| {
                                    if skin {
                                        a.sidebar.skin = id
                                    } else {
                                        a.dense = id == 1
                                    }
                                })
                            }))
                    }))
            }))
    }

    fn sidebar_behavior(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let option = |title, desc| {
            row()
                .gap(px(14.))
                .py(px(11.))
                .border_b_1()
                .border_color(rgb(p.line))
                .child(
                    col()
                        .gap(px(3.))
                        .min_w_0()
                        .flex_1()
                        .child(text(title, 13., p.text).font_weight(FontWeight::MEDIUM))
                        .child(text(desc, 12., p.muted).line_height(px(18.))),
                )
        };
        let filter = option(
            self.t("显示项目过滤按钮", "Show project filter buttons"),
            self.t(
                "在项目栏显示“全部 / 已开启 / 已置顶”；关闭后自动恢复全部项目。",
                "Show All / Open / Pinned in the sidebar. Hiding them restores all projects.",
            ),
        )
        .child(self.preference_switch(
            "side-filter",
            a.sidebar.filter,
            p,
            |ui, _| {
                let sidebar = &mut ui.prefs.appearance.sidebar;
                sidebar.filter = !sidebar.filter;
                ui.preferences.project_filter = Default::default();
            },
            cx,
        ));
        let merged = option(
            self.t("侧边栏快捷切换", "Sidebar quick switching"),
            self.t(
                "合并为可切换标签的面板。关闭后可分别打开实时统计与 Git 变更。",
                "Use a shared panel with tabs. Turn off to open stats and Git changes separately.",
            ),
        )
        .child(self.preference_switch(
            "side-merged",
            a.sidebar.merged,
            p,
            |ui, _| {
                let sidebar = &mut ui.prefs.appearance.sidebar;
                sidebar.merged = !sidebar.merged;
                ui.preferences.stats_beside_git = false;
            },
            cx,
        ));
        let single = option(
            self.t(
                "一次只打开一个终端侧边面板",
                "Only one terminal side panel at a time",
            ),
            self.t(
                "关闭此项和快捷切换后，可同时查看实时统计与 Git 变更。",
                "Turn off both this and quick switching to show stats and Git together.",
            ),
        )
        .child(self.preference_switch(
            "side-single",
            a.sidebar.single,
            p,
            |ui, _| {
                let sidebar = &mut ui.prefs.appearance.sidebar;
                sidebar.single = !sidebar.single;
                ui.preferences.stats_beside_git = false;
            },
            cx,
        ));
        let counts = row()
            .h(px(42.))
            .child(
                text(
                    self.t("目录与运行数量", "Folder and running counts"),
                    13.,
                    p.text,
                )
                .flex_1(),
            )
            .child(self.preference_switch(
                "side-count",
                a.counts,
                p,
                |ui, _| ui.prefs.appearance.counts = !ui.prefs.appearance.counts,
                cx,
            ));
        let widths = row()
            .gap(px(8.))
            .child(
                text(
                    self.t("侧栏宽度 · 左 / 右", "Panel widths · left / right"),
                    13.,
                    p.text,
                )
                .flex_1(),
            )
            .child(p.badge(format!(
                "{} / {} px",
                self.prefs.left_width, self.prefs.right_width
            )))
            .child(
                p.button("reset-widths", self.t("还原", "Reset"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if !ui.provider_writable(cx) {
                            return;
                        }
                        let d = crate::model::Settings::default();
                        ui.prefs.left_width = d.left_width;
                        ui.prefs.right_width = d.right_width;
                        ui.save();
                        cx.notify();
                    })),
            );
        col()
            .gap(px(4.))
            .child(text(self.t("侧栏密度", "Sidebar density"), 12., p.sub).mb(px(5.)))
            .child(self.sidebar_choices(false, width, p, cx))
            .child(filter)
            .child(merged)
            .child(single)
            .child(counts)
            .child(widths)
    }

    fn side_title(&self, group: Group, id: usize) -> &'static str {
        match group {
            Group::Stats => [
                self.t("会话", "Session"),
                self.t("Token 用量", "Token usage"),
                self.t("今日用量", "Today's usage"),
            ][id],
            Group::Resources => [
                self.t("系统", "System"),
                "CPU",
                self.t("内存", "Memory"),
                self.t("网络", "Network"),
                self.t("磁盘", "Disk"),
                "GPU",
            ][id],
            Group::Rail => [
                self.t("实时统计", "Live stats"),
                self.t("Git 变更", "Git changes"),
                self.t("文件", "Files"),
                self.t("供应商", "Providers"),
            ][id],
        }
    }

    fn sidebar_order(&self, group: Group, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let list = group.entries(a);
        let gid = group as usize;
        let visible = list.iter().filter(|x| x.1).count();
        col()
            .gap(px(5.))
            .when(group == Group::Rail, |el| {
                let actions = [
                    self.t("命令模板", "Templates"),
                    self.t("全屏", "Fullscreen"),
                    self.t("历史会话", "Session history"),
                ];
                el.child(text(self.t("终端工具栏", "Terminal toolbar"), 12., p.sub))
                    .children(actions.into_iter().enumerate().map(|(i, label)| {
                        row()
                            .h(px(38.))
                            .px(px(10.))
                            .child(text(label, 13., p.text).flex_1())
                            .child(self.preference_switch(
                                ("side-action", i),
                                a.sidebar.shortcuts[i],
                                p,
                                move |ui, _| {
                                    let v = &mut ui.prefs.appearance.sidebar.shortcuts[i];
                                    *v = !*v;
                                },
                                cx,
                            ))
                    }))
            })
            .children(list.iter().enumerate().map(|(index, &(key, on))| {
                let title = self.side_title(group, key);
                let drag = Drag {
                    group,
                    key,
                    index,
                    title,
                    theme: p,
                };
                let uid = gid * 10 + key;
                let arrow = |up: bool| {
                    let target = if up {
                        index.checked_sub(1)
                    } else {
                        Some(index + 1)
                    }
                    .and_then(|j| list.get(j))
                    .map(|x| x.0);
                    let path = if up {
                        "M12 20V4 M5 11l7-7 7 7"
                    } else {
                        "M12 4v16 M5 13l7 7 7-7"
                    };
                    p.icon_button((if up { "card-up" } else { "card-down" }, uid), path)
                        .when(target.is_none(), |e| e.opacity(0.25).cursor_default())
                        .when_some(target, |e, to| {
                            e.tooltip(p.tip(if up {
                                self.t("上移", "Move up")
                            } else {
                                self.t("下移", "Move down")
                            }))
                            .on_click(cx.listener(
                                move |ui, _, _, cx| {
                                    ui.edit_sidebar(cx, |a| group.reorder(a, key, to))
                                },
                            ))
                        })
                };
                row()
                    .id(("side-card", uid))
                    .flex_none()
                    .px(px(9.))
                    .h(px(42.))
                    .gap(px(6.))
                    .bg(rgb(p.bg))
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded_md()
                    .drag_over::<Drag>(move |s, d, _, _| {
                        if d.group != group || d.key == key {
                            return s;
                        }
                        let s = s.bg(rgb(p.active)).border_color(rgb(p.accent));
                        if d.index < index {
                            s.border_b_2()
                        } else {
                            s.border_t_2()
                        }
                    })
                    .on_drop(cx.listener(move |ui, d: &Drag, _, cx| {
                        if d.group == group && d.key != key {
                            ui.edit_sidebar(cx, |a| group.reorder(a, d.key, key));
                        }
                    }))
                    .child(
                        row()
                            .id(("side-handle", uid))
                            .w(px(24.))
                            .h(px(32.))
                            .justify_center()
                            .rounded_md()
                            .cursor(gpui::CursorStyle::OpenHand)
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .child(bold_icon(GRIP, 16., p.muted))
                            .when(!cx.has_active_drag(), |e| {
                                e.tooltip(p.tip(self.t("拖动排序", "Drag to reorder")))
                            })
                            .on_drag(drag, |d, _, _, cx| cx.new(|_| *d)),
                    )
                    .child(text(title, 13., p.text).flex_1().min_w_0().truncate())
                    .child(arrow(true))
                    .child(arrow(false))
                    .child(if group == Group::Rail && on && visible == 1 {
                        self.switch_view(("side-visible", uid), on, p)
                            .cursor_default()
                            .opacity(0.6)
                            .tooltip(p.tip(
                                self.t("至少保留一个面板入口", "Keep at least one panel visible"),
                            ))
                    } else {
                        self.preference_switch(
                            ("side-visible", uid),
                            on,
                            p,
                            move |ui, _| {
                                if let Some(item) = group
                                    .edit(&mut ui.prefs.appearance)
                                    .iter_mut()
                                    .find(|v| v.0 == key)
                                {
                                    item.1 = !item.1;
                                }
                            },
                            cx,
                        )
                    })
            }))
            .child(
                row()
                    .justify_end()
                    .mt(px(6.))
                    .gap(px(7.))
                    .child(
                        p.button(("side-reset", gid), self.t("恢复默认排序", "Reset order"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_sidebar(cx, |a| {
                                    let list = group.edit(a);
                                    list.sort_by_key(|v| {
                                        if group == Group::Rail {
                                            [1, 3, 0, 2][v.0]
                                        } else {
                                            v.0
                                        }
                                    });
                                });
                            })),
                    )
                    .child(
                        p.button(
                            ("side-all", gid),
                            if group == Group::Rail {
                                self.t("显示全部", "Show all")
                            } else {
                                self.t("显示全部卡片", "Show all cards")
                            },
                        )
                        .text_color(rgb(p.accent))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.edit_sidebar(cx, |a| {
                                for (_, on) in group.edit(a) {
                                    *on = true;
                                }
                                if group == Group::Rail {
                                    a.sidebar.shortcuts = [true; 3];
                                }
                            })
                        })),
                    ),
            )
    }

    pub(super) fn sidebar_settings(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let groups = [
            (self.t("侧栏与行为", "Sidebar and behavior"), None),
            (self.t("侧边面板皮肤", "Side panel skin"), None),
            (
                self.t("实时统计卡片", "Realtime stats cards"),
                Some(Group::Stats),
            ),
            (
                self.t("资源监控卡片", "Resource monitor cards"),
                Some(Group::Resources),
            ),
            (self.t("工具栏", "Toolbar"), Some(Group::Rail)),
        ];
        col()
            .gap(px(14.))
            .flex_none()
            .children(groups.into_iter().enumerate().map(|(id, (title, group))| {
                let open = a.sidebar.expanded[id];
                col()
                    .flex_none()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded_lg()
                    .child(
                        row()
                            .id(("sidebar-section", id))
                            .h(px(48.))
                            .px(px(15.))
                            .cursor_pointer()
                            .gap(px(9.))
                            .rounded_lg()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .child(icon(if open { DOWN } else { CHEVRON }, 15., p.muted))
                            .child(
                                text(title, 14., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .when_some(group.filter(|&g| g != Group::Rail), |e, g| {
                                let list = g.entries(a);
                                let shown = list.iter().filter(|x| x.1).count();
                                e.child(
                                    p.badge(format!(
                                        "{shown}/{} {}",
                                        list.len(),
                                        self.t("显示", "shown")
                                    ))
                                    .text_color(rgb(p.accent))
                                    .bg(rgb(p.active)),
                                )
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_sidebar(cx, |a| a.sidebar.expanded[id] = !open)
                            })),
                    )
                    .when(open, |e| {
                        let content = match group {
                            Some(g) => self.sidebar_order(g, p, cx),
                            None if id == 0 => self.sidebar_behavior(width, p, cx),
                            None => self.sidebar_choices(true, width, p, cx),
                        };
                        e.child(content.flex_none().px(px(16.)).pb(px(15.)))
                    })
            }))
    }
}

#[test]
fn sidebar_card_visibility_follows_the_dragged_key() {
    let mut a = Appearance::default();
    a.sidebar.resources[3].1 = false;
    Group::Resources.reorder(&mut a, 3, 0);
    assert_eq!(a.sidebar.resources[0], (3, false));
    assert!(a.sidebar.needs_rates());
    a.sidebar.resources[4].1 = false;
    assert!(!a.sidebar.needs_rates());
    assert!(a.sidebar.needs_gpu());
    Group::Resources.reorder(&mut a, 5, 1);
    assert_eq!(a.sidebar.resources[2], (5, true));
    a.sidebar.resources[2].1 = false;
    assert!(!a.sidebar.needs_gpu());
    assert!(a.sidebar.shows_today());
    assert!(a.sidebar.valid());
    a.sidebar.stats[1].0 = 0;
    assert!(!a.sidebar.valid());
}
