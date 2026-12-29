//! Keep the order and visibility of the two card lists independent of the rail.
mod cards;
mod charts;
mod composition;
mod cpu_cat;
mod live;
mod metrics;
#[cfg(windows)]
mod screenshot;
mod tools;

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum SideView {
    #[default]
    Stats,
    Resources,
}

pub(super) use composition::CompositionFocus;

use super::appearance::Appearance;
use crate::{dock::RailAction, model::Panel, style::*, workspace::Workspace};
use gpui::{Div, FontWeight, Render, Window, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Sidebar {
    pub(super) expanded: [bool; 5],
    pub(super) skin: usize,
    pub(crate) filter: bool,
    pub(crate) merged: bool,
    pub(crate) single: bool,
    pub(crate) shortcuts: [bool; 3],
    /// 系统资源、后台任务入口。
    #[serde(deserialize_with = "read_extra")]
    pub(crate) extra: [bool; 2],
    pub(crate) cpu_cat: bool,
    #[serde(deserialize_with = "read_stats")]
    pub(super) stats: Vec<(usize, bool)>,
    #[serde(deserialize_with = "read_resources")]
    pub(super) resources: Vec<(usize, bool)>,
}

impl Sidebar {
    /// 只替换出厂皮肤，另外选过的不动。
    pub(super) fn follow_frame(&mut self) {
        if self.skin == Self::default().skin {
            self.skin = 0;
        }
    }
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
            extra: [true; 2],
            cpu_cat: false,
            stats: [0, 1, 3, 8, 4, 2, 5, 6, 7]
                .into_iter()
                .map(|i| (i, i < 6 || i == 8))
                .collect(),
            resources: (0..7).map(|i| (i, true)).collect(),
        }
    }
}

type Cards = Vec<(usize, bool)>;

fn read_stats<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Cards, D::Error> {
    let mut list = Cards::deserialize(d)?;
    if list.len() == 3 && (0..3).all(|id| list.iter().any(|v| v.0 == id)) {
        let at = list.iter().position(|v| v.0 == 2).unwrap();
        let show = list.iter().any(|v| v.1);
        list.splice(at..at, (3..8).map(|id| (id, show)));
    }
    // 旧布局没有「上下文构成」，插到「模型与上下文」之前；全部隐藏时保持隐藏。
    if list.len() == 8
        && !list.iter().any(|v| v.0 == 8)
        && let Some(at) = list.iter().position(|v| v.0 == 4)
    {
        let show = list.iter().any(|v| v.1);
        list.insert(at, (8, show));
    }
    // 只迁移旧的默认九卡顺序，不覆盖用户自定义的排序。
    if list.iter().map(|v| v.0).eq([0, 1, 3, 4, 8, 2, 5, 6, 7]) {
        list.swap(3, 4);
    }
    Ok(list)
}
// 旧配置的首位是已移除的时间轴入口。
fn read_extra<'de, D: serde::Deserializer<'de>>(d: D) -> Result<[bool; 2], D::Error> {
    match Vec::deserialize(d)?[..] {
        [_, resources, tasks] | [resources, tasks] => Ok([resources, tasks]),
        _ => Err(serde::de::Error::custom("invalid toolbar entries")),
    }
}
fn read_resources<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Cards, D::Error> {
    let mut list = Cards::deserialize(d)?;
    if list.len() == 6 && (0..6).all(|id| list.iter().any(|v| v.0 == id)) {
        list.push((6, list.iter().any(|v| v.1)));
    }
    Ok(list)
}
impl Sidebar {
    pub(super) fn valid(&self) -> bool {
        let valid = |list: &[(usize, bool)], len| {
            list.len() == len && (0..len).all(|id| list.iter().any(|x| x.0 == id))
        };
        self.skin < 6 && valid(&self.stats, 9) && valid(&self.resources, 7)
    }
    pub(super) fn resource_items(&self) -> impl Iterator<Item = usize> + '_ {
        self.resources
            .iter()
            .filter_map(|&(id, on)| on.then_some(id))
    }
    pub(super) fn shows_today(&self) -> bool {
        self.stats.contains(&(2, true))
    }
    pub(crate) fn shows_usage(&self) -> bool {
        self.stats.iter().any(|&(id, on)| on && id != 2)
    }
    pub(crate) fn shows_composition(&self) -> bool {
        self.stats.contains(&(8, true))
    }
}

// 按持久化的面板编号查找，显示位置不参与读写偏好。
const RAIL_PANELS: [Panel; 4] = [Panel::Stats, Panel::Git, Panel::Files, Panel::Providers];

impl Appearance {
    pub(crate) fn rail_actions(&self) -> [(RailAction, bool); 6] {
        let mut panels: [_; 4] = std::array::from_fn(|index| {
            let (key, on) = self.rail[index];
            (RailAction::Panel(RAIL_PANELS[key]), on)
        });
        // 只把原默认顺序中的 Git 移到文件旁边。隐藏项也参与判断，避免误改自定义顺序。
        if panels.map(|(action, _)| action)
            == [Panel::Files, Panel::Stats, Panel::Providers, Panel::Git].map(RailAction::Panel)
        {
            panels[1..].rotate_right(1);
        }
        let [first, second, third, fourth] = panels;
        [
            first,
            second,
            (RailAction::Resources, self.sidebar.extra[0]),
            (RailAction::Tasks, self.sidebar.extra[1]),
            third,
            fourth,
        ]
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Stats,
    Resources,
}
impl Group {
    fn entries(self, a: &Appearance) -> &[(usize, bool)] {
        match self {
            Group::Stats => &a.sidebar.stats,
            Group::Resources => &a.sidebar.resources,
        }
    }
    fn edit(self, a: &mut Appearance) -> &mut Vec<(usize, bool)> {
        match self {
            Group::Stats => &mut a.sidebar.stats,
            Group::Resources => &mut a.sidebar.resources,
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

const GRIP: &str = "GripVertical";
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
                    .child(icon(GRIP, 16., p.text))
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
        let cols = if skin {
            (((width - 24.) / 290.) as usize).clamp(1, 6)
        } else if width < 450. {
            1
        } else {
            2
        };
        let options = [
            (
                self.t("跟随工作台", "Follow workspace"),
                self.t(
                    "与标签栏、信息栏使用同一组颜色。",
                    "Same colors as the tab and info bars.",
                ),
            ),
            (
                self.t("经典终端", "Classic Terminal"),
                self.t(
                    "保留旧版黑底实时统计配色。",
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
                        if id >= count {
                            return col()
                                .id(("skin-spacer", id))
                                .flex_1()
                                .p(px(12.))
                                .border_1()
                                .border_color(gpui::transparent_black());
                        }
                        let (title, desc) = if skin { options[id] } else { density[id] };
                        let on = id == selected;
                        col()
                            .id((if skin { "side-skin" } else { "side-density" }, id))
                            .flex_1()
                            .min_w_0()
                            .gap(px(3.))
                            .border_1()
                            .rounded_lg()
                            .p(px(12.))
                            .bg(rgb(if on { p.hover } else { p.nav }))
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
                                                .child(icon(CHECK, 11., p.on_primary)),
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
        let counts = option(
            self.t("显示项目树计数", "Show project tree counts"),
            self.t(
                "在文件夹旁显示项目数，在项目旁显示运行中的终端数。",
                "Show project counts next to folders and live terminal counts next to projects.",
            ),
        )
        .child(self.preference_switch(
            "side-counts",
            a.counts,
            p,
            |ui, _| ui.prefs.appearance.counts = !ui.prefs.appearance.counts,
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
        let cat = option(
            self.t("系统资源cat","CPU cat"),
            self.t(
                "只控制终端侧边栏下方 CPU 小猫的显示隐藏；系统资源监控按钮在工具栏设置中控制。",
                "Show the CPU cat at the bottom of the terminal toolbar. The resource monitor has its own switch.",
            ),
        )
        .child(self.preference_switch("side-cat",a.sidebar.cpu_cat,p,|ui,_|{let s=&mut ui.prefs.appearance.sidebar;s.cpu_cat = !s.cpu_cat;},cx));
        col()
            .gap(px(4.))
            .child(text(self.t("侧栏密度", "Sidebar density"), 12., p.sub).mb(px(5.)))
            .child(self.sidebar_choices(false, width, p, cx))
            .child(filter)
            .child(counts)
            .child(merged)
            .child(single)
            .child(cat)
    }

    fn side_title(&self, group: Group, id: usize) -> &'static str {
        match group {
            Group::Stats => [
                self.t("会话", "Session"),
                self.t("Token 用量", "Token usage"),
                self.t("今日项目用量", "Project usage today"),
                self.t("Token 趋势", "Token trend"),
                self.t("模型与上下文", "Model and context"),
                self.t("工具调用", "Tool calls"),
                self.t("Agent 能力", "Agent capabilities"),
                self.t("最新变更", "Latest changes"),
                self.t("上下文构成", "Context composition"),
            ][id],
            Group::Resources => [
                self.t("系统", "System"),
                "CPU",
                self.t("内存", "Memory"),
                self.t("网络", "Network"),
                self.t("磁盘", "Disk"),
                "GPU",
                self.t("进程排行", "Top processes"),
            ][id],
        }
    }

    fn toolbar_grid(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let actions = a.rail_actions();
        let labels = [
            self.t("命令模板", "Templates"),
            self.t("全屏", "Fullscreen"),
            self.t("历史会话", "Session history"),
        ];
        let cols = (((width - 26.) / 248.) as usize).clamp(1, 9);
        col()
            .gap(px(8.))
            .child(text(self.t("终端工具栏", "Terminal toolbar"), 12., p.sub))
            .children((0..9).step_by(cols).map(|base| {
                row().gap(px(8.)).children((base..base + cols).map(|i| {
                    let cell = row().flex_1().min_w_0();
                    if i >= 9 {
                        return cell;
                    }
                    let (label, on, action) = if i < labels.len() {
                        (labels[i], a.sidebar.shortcuts[i], None)
                    } else {
                        let (action, on) = actions[i - labels.len()];
                        let label = match action {
                            RailAction::Panel(Panel::Files) => self.t("文件", "Files"),
                            RailAction::Panel(Panel::Git) => self.t("Git 工作区", "Git workspace"),
                            RailAction::Panel(Panel::Stats) => self.t("实时统计", "Live stats"),
                            RailAction::Panel(Panel::Providers) => self.t("供应商", "Providers"),
                            RailAction::Resources => self.t("系统资源监控", "System resources"),
                            RailAction::Tasks => self.t("后台任务", "Background tasks"),
                        };
                        (label, on, Some(action))
                    };
                    cell.h(px(44.))
                        .px(px(12.))
                        .gap(px(8.))
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(p.line))
                        .child(text(label, 13., p.text).flex_1().min_w_0().truncate())
                        .child(self.preference_switch(
                            ("side-action", i),
                            on,
                            p,
                            move |ui, cx| {
                                let a = &mut ui.prefs.appearance;
                                if let Some(RailAction::Panel(panel)) = action {
                                    if on && a.rail.iter().filter(|v| v.1).count() == 1 {
                                        ui.show(
                                            ui.t(
                                                "至少保留一个面板入口",
                                                "Keep at least one panel visible",
                                            ),
                                            cx,
                                        );
                                        return;
                                    }
                                    if let Some(v) =
                                        a.rail.iter_mut().find(|v| RAIL_PANELS[v.0] == panel)
                                    {
                                        v.1 = !on;
                                    }
                                } else if action.is_none() {
                                    a.sidebar.shortcuts[i] = !on;
                                } else {
                                    let key = usize::from(action == Some(RailAction::Tasks));
                                    a.sidebar.extra[key] = !on;
                                }
                            },
                            cx,
                        ))
                }))
            }))
    }

    fn sidebar_order(&self, group: Group, p: Theme, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let list = group.entries(a);
        let gid = group as usize;
        col()
            .flex_none()
            .child(
                col()
                    .flex_none()
                    .rounded_lg()
                    .overflow_hidden()
                    .border_1()
                    .border_color(rgb(p.line))
                    .py(px(10.))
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
                            let path = if up { "ArrowUp" } else { "ArrowDown" };
                            p.icon_button((if up { "card-up" } else { "card-down" }, uid), path)
                                .when(target.is_none(), |e| e.opacity(0.25).cursor_default())
                                .when_some(target, |e, to| {
                                    e.tooltip(p.tip(if up {
                                        self.t("上移", "Move up")
                                    } else {
                                        self.t("下移", "Move down")
                                    }))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.edit_sidebar(cx, |a| group.reorder(a, key, to))
                                    }))
                                })
                        };
                        row()
                            .id(("side-card", uid))
                            .flex_none()
                            .px(px(12.))
                            .h(px(47.))
                            .gap(px(7.))
                            .when(index > 0, |e| e.border_t_1().border_color(rgb(p.line)))
                            .hover(move |s| s.bg(rgb(p.hover)))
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
                                    .child(icon(GRIP, 16., p.text))
                                    .when(!cx.has_active_drag(), |e| {
                                        e.tooltip(p.tip(self.t("拖动排序", "Drag to reorder")))
                                    })
                                    .on_drag(drag, |d, _, _, cx| cx.new(|_| *d)),
                            )
                            .child(text(title, 13., p.text).flex_1().min_w_0().truncate())
                            .child(arrow(true))
                            .child(arrow(false))
                            .child(self.preference_switch(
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
                            ))
                    })),
            )
            .child(
                row()
                    .justify_end()
                    .mt(px(6.))
                    .gap(px(7.))
                    .child(
                        p.button(("side-reset", gid), self.t("恢复默认排序", "Reset order"))
                            .border_0()
                            .bg(rgb(p.panel))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_sidebar(cx, |a| {
                                    let list = group.edit(a);
                                    list.sort_by_key(|v| {
                                        if group == Group::Stats {
                                            [0, 1, 5, 2, 3, 6, 7, 8, 4][v.0]
                                        } else {
                                            v.0
                                        }
                                    });
                                });
                            })),
                    )
                    .child(
                        p.button(("side-all", gid), self.t("显示全部卡片", "Show all cards"))
                            .border_0()
                            .bg(rgb(p.panel))
                            .text_color(rgb(p.text))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.edit_sidebar(cx, |a| {
                                    for (_, on) in group.edit(a) {
                                        *on = true;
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
            (self.t("工具栏", "Toolbar"), None),
        ];
        col()
            .gap(px(22.))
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
                            .child(
                                text(title, 14., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .flex_1(),
                            )
                            .child(icon(if open { "ChevronUp" } else { DOWN }, 16., p.muted))
                            .when_some(group, |e, g| {
                                let list = g.entries(a);
                                let shown = list.iter().filter(|x| x.1).count();
                                e.child(
                                    p.badge(format!(
                                        "{shown}/{} {}",
                                        list.len(),
                                        self.t("显示", "shown")
                                    ))
                                    .text_color(rgb(p.text))
                                    .rounded_full()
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
                            None if id == 4 => self.toolbar_grid(width, p, cx),
                            None => self.sidebar_choices(true, width, p, cx),
                        };
                        e.child(
                            content
                                .flex_none()
                                .border_t_1()
                                .border_color(rgb(p.line))
                                .pt(px(if group.is_some() { 4. } else { 15. }))
                                .px(px(16.))
                                .pb(px(15.)),
                        )
                    })
            }))
    }
}

#[test]
fn toolbar_order_preserves_saved_visibility_and_custom_panel_order() {
    use RailAction::{Panel as Tab, Resources, Tasks};
    let mut a = Appearance::default();
    let saved = a.rail.clone();
    assert_eq!(a.sidebar.shortcuts, [true; 3]);
    assert_eq!(
        a.rail_actions(),
        [
            (Tab(Panel::Files), true),
            (Tab(Panel::Git), true),
            (Resources, true),
            (Tasks, true),
            (Tab(Panel::Stats), true),
            (Tab(Panel::Providers), true),
        ]
    );
    assert_eq!(a.rail, saved);
    a.rail[0].1 = false;
    a.sidebar.extra = [false, true];
    assert_eq!(a.rail_actions()[0], (Tab(Panel::Files), false));
    assert_eq!(a.rail_actions()[1], (Tab(Panel::Git), true));
    a.rail = vec![(3, true), (0, false), (1, true), (2, false)];
    let loaded: Appearance = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
    assert_eq!(loaded.sidebar.extra, [false, true]);
    // 旧配置带有时间轴入口，其余两项保持原选择。
    let old: Sidebar = serde_json::from_str(r#"{"extra":[true,false,true]}"#).unwrap();
    assert_eq!(old.extra, [false, true]);
    assert_eq!(
        loaded.rail_actions(),
        [
            (Tab(Panel::Providers), true),
            (Tab(Panel::Stats), false),
            (Resources, false),
            (Tasks, true),
            (Tab(Panel::Git), true),
            (Tab(Panel::Files), false),
        ]
    );
}

#[test]
fn default_live_cards_match_desktop_without_resetting_saved_choices() {
    let sidebar = Sidebar::default();
    let visible = sidebar
        .stats
        .iter()
        .filter(|(_, on)| *on)
        .map(|(id, _)| *id)
        .collect::<Vec<_>>();
    assert_eq!(visible, [0, 1, 3, 8, 4, 2, 5]);
    let mut custom = sidebar;
    custom.stats.reverse();
    custom.stats[0].1 = true;
    let loaded: Sidebar = serde_json::from_str(&serde_json::to_string(&custom).unwrap()).unwrap();
    assert_eq!(loaded.stats, custom.stats);
}

#[test]
fn sidebar_card_visibility_follows_the_dragged_key() {
    let mut a = Appearance::default();
    a.sidebar.resources[3].1 = false;
    Group::Resources.reorder(&mut a, 3, 0);
    assert_eq!(a.sidebar.resources[0], (3, false));
    assert!(a.sidebar.resource_items().any(|id| matches!(id, 3 | 4)));
    a.sidebar.resources[4].1 = false;
    assert!(!a.sidebar.resource_items().any(|id| matches!(id, 3 | 4)));
    assert!(a.sidebar.resource_items().any(|id| id == 5));
    Group::Resources.reorder(&mut a, 5, 1);
    assert_eq!(a.sidebar.resources[2], (5, true));
    a.sidebar.resources[2].1 = false;
    assert!(!a.sidebar.resource_items().any(|id| id == 5));
    assert!(a.sidebar.shows_today());
    assert!(a.sidebar.valid());
    a.sidebar.stats[1].0 = 0;
    assert!(!a.sidebar.valid());
}

#[test]
fn old_card_layout_keeps_hidden_keys_and_order() {
    let s:Sidebar=serde_json::from_str(r#"{"stats":[[2,false],[1,true],[0,false]],"resources":[[0,false],[1,false],[2,false],[3,false],[4,false],[5,false]]}"#).unwrap();
    assert!(s.valid());
    assert_eq!(&s.stats[6..], &[(2, false), (1, true), (0, false)]);
    // 只补上缺少的卡片，已有顺序与隐藏状态不变。
    let stats = |on: bool| {
        let list = [7, 4, 0, 1, 2, 3, 5, 6].map(|id| (id, on && id != 4));
        let json = serde_json::json!({ "stats": list }).to_string();
        serde_json::from_str::<Sidebar>(&json).unwrap()
    };
    assert_eq!(
        &stats(true).stats[..4],
        &[(7, true), (8, true), (4, false), (0, true)]
    );
    assert!(stats(false).valid() && !stats(false).shows_composition());
    assert!(s.resource_items().next().is_none());
    assert_eq!(
        Sidebar::default()
            .stats
            .iter()
            .map(|v| v.0)
            .collect::<Vec<_>>(),
        [0, 1, 3, 8, 4, 2, 5, 6, 7]
    );
    let custom = serde_json::json!({
        "stats": [[1, true], [0, true], [4, true], [8, true], [3, true], [2, true], [5, true], [6, true], [7, true]]
    });
    let custom: Sidebar = serde_json::from_value(custom).unwrap();
    assert_eq!(
        custom.stats.iter().map(|v| v.0).collect::<Vec<_>>(),
        [1, 0, 4, 8, 3, 2, 5, 6, 7]
    );
}
