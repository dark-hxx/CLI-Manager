use super::*;
use crate::{
    settings::{
        palettes::{mix, ratio},
        status_bar::rate,
    },
    workspace::Page,
};

impl Workspace {
    pub(super) fn skin_colors(&self, id: usize) -> [u32; 3] {
        match id {
            1 => [0x0a0a0a, 0xececec, 0x3dd68c],
            2 => [0xfbf4e8, 0x2e2418, 0x2f8797],
            3 => [0xfff2e4, 0x331d12, 0xc77a1d],
            4 => [0xf8efe1, 0x2b251d, 0x4f8790],
            5 => [0xf6eadc, 0x30251c, 0x596f9c],
            _ => {
                let t = self.prefs.appearance.terminal_palette(self.prefs.light);
                [t.background, t.foreground, t.ansi[6]]
            }
        }
    }

    pub(crate) fn side_theme(&self) -> Theme {
        let [bg, fg, accent] = self.skin_colors(self.prefs.appearance.sidebar.skin);
        let light = ratio(bg, 0) > ratio(bg, 0xffffff);
        let mut p = Theme::new(light);
        let fg = if ratio(bg, fg) >= 4.5 {
            fg
        } else if light {
            0
        } else {
            0xffffff
        };
        let accent = if ratio(bg, accent) >= 3. {
            accent
        } else {
            mix(bg, fg, 80)
        };
        p.bg = bg;
        p.rail = bg;
        p.nav = bg;
        p.panel = mix(bg, fg, 5);
        p.line = mix(bg, fg, 15);
        p.hover = mix(bg, fg, 10);
        p.text = fg;
        p.sub = mix(bg, fg, 85);
        p.muted = mix(bg, fg, 70);
        p.accent = accent;
        p.active = mix(bg, accent, 19);
        p.primary = accent;
        p.on_primary = if ratio(accent, 0) > ratio(accent, 0xffffff) {
            0
        } else {
            0xffffff
        };
        p
    }
    fn stats_card(&self, group: Group, id: usize, p: Theme, cx: &Context<Self>) -> Div {
        let title = self.side_title(group, id);
        let body = col()
            .flex_none()
            .p(px(12.))
            .gap(px(8.))
            .rounded_lg()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD));
        let line = |label: &str, value: String| {
            row()
                .gap(px(7.))
                .child(text(label, 12., p.muted).flex_1().min_w_0().truncate())
                .child(text(value, 12., p.text).max_w(px(145.)).truncate())
        };
        let s = self.preferences.stats;
        let labels = self.labels();
        match (group, id) {
            (Group::Stats, 0) => body
                .child(line(labels[4], self.info(4)))
                .child(line(labels[10], self.info(10)))
                .children(self.tabs.iter().map(|t| {
                    let id = t.id;
                    let project = t.project;
                    row()
                        .id(("stats-session", id))
                        .cursor_pointer()
                        .gap(px(7.))
                        .px(px(5.))
                        .h(px(29.))
                        .rounded_md()
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(crate::editor::tool_icon(t.tool, p))
                        .child(
                            text(
                                format!(
                                    "{} · {}",
                                    self.prefs.project(project).map_or("—", |p| p.name.as_str()),
                                    self.prefs.tool_label(t.tool)
                                ),
                                12.,
                                p.text,
                            )
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                        )
                        .child(dot(if t.live() { p.green } else { p.muted }))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.choose(project, cx);
                            ui.focus_tab(id, cx);
                        }))
                })),
            (Group::Stats, 1) => {
                let Some(usage) = self.linked_usage() else {
                    return body.child(text(
                        self.t("尚未关联主会话记录", "No linked parent session"),
                        12.,
                        p.muted,
                    ));
                };
                let totals: [u64; 4] =
                    std::array::from_fn(|n| usage.rows.values().map(|r| r[n]).sum());
                let labels = [
                    self.t("输入", "Input"),
                    self.t("输出", "Output"),
                    self.t("缓存读取", "Cache read"),
                    self.t("缓存写入", "Cache write"),
                ];
                body.child(text(
                    if usage.partial {
                        self.t("主会话 · 部分统计", "Parent session · partial")
                    } else {
                        self.t("主会话累计", "Parent session totals")
                    },
                    12.,
                    p.muted,
                ))
                .children(
                    labels
                        .iter()
                        .zip(totals)
                        .map(|(l, n)| line(l, n.to_string())),
                )
            }
            (Group::Stats, 2) => {
                let (value, tip) = self.daily_label();
                let (cost, note) = self.daily_cost_label();
                body.child(
                    row()
                        .id("stats-today")
                        .tooltip(p.tip(tip))
                        .child(line(labels[15], value).w_full()),
                )
                .child(
                    row()
                        .id("stats-cost")
                        .tooltip(p.tip(note))
                        .child(line(labels[16], cost).w_full()),
                )
            }
            (Group::Resources, 0) => body
                .child(line(
                    self.t("操作系统", "OS"),
                    format!("{} · {}", std::env::consts::OS, std::env::consts::ARCH),
                ))
                .child(text(self.info(8), 12., p.sub)),
            (Group::Resources, 1 | 2) => {
                let percent = if id == 1 {
                    s.cpu
                } else {
                    s.memory.map(u64::from)
                };
                body.child(text(
                    percent.map_or_else(|| "—".into(), |v| format!("{v}%")),
                    16.,
                    p.text,
                ))
                .when_some(percent, |e, v| {
                    e.child(
                        row().h(px(5.)).rounded_full().bg(rgb(p.line)).child(
                            row()
                                .h_full()
                                .rounded_full()
                                .w(gpui::relative(v.min(100) as f32 / 100.))
                                .bg(rgb(if id == 1 { p.green } else { p.blue })),
                        ),
                    )
                })
            }
            (Group::Resources, 3 | 4) => {
                let offset = if id == 3 { 0 } else { 2 };
                body.children(
                    (offset..offset + 2)
                        .map(|i| line(labels[11 + i], s.rates[i].map_or_else(|| "—".into(), rate))),
                )
            }
            (Group::Resources, 5) => body
                .child(line(
                    self.t("引擎占用率", "Engine usage"),
                    s.gpu.map_or_else(|| "—".into(), |v| format!("{v}%")),
                ))
                .child(line(
                    labels[23],
                    s.vram
                        .map_or_else(|| "—".into(), |v| format!("{} MiB", v / 1_048_576)),
                )),
            _ => body,
        }
    }

    pub(crate) fn stats_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let sidebar = &self.prefs.appearance.sidebar;
        let groups = [
            (
                Group::Stats,
                &sidebar.stats,
                self.t("实时统计", "Realtime stats"),
            ),
            (
                Group::Resources,
                &sidebar.resources,
                self.t("资源监控", "Resource monitor"),
            ),
        ];
        col().flex_1().min_h_0().child(
            col()
                .id("stats-scroll")
                .overflow_y_scroll()
                .p(px(12.))
                .gap(px(14.))
                .child(
                    p.button(
                        "stats-usage",
                        self.t("查看会话用量与费用", "Session usage and costs"),
                    )
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.open_sessions(ui.project_id(), cx);
                        ui.show_session_usage(true, cx);
                    })),
                )
                .children(groups.into_iter().map(|(group, list, title)| {
                    let empty = !list.iter().any(|x| x.1);
                    col()
                        .flex_none()
                        .gap(px(7.))
                        .child(text(title, 14., p.sub).font_weight(FontWeight::SEMIBOLD))
                        .children(
                            list.iter()
                                .filter(|x| x.1)
                                .map(|x| self.stats_card(group, x.0, p, cx)),
                        )
                        .when(empty, |e| {
                            e.child(
                                p.button(
                                    ("side-configure", group as usize),
                                    self.t("所有卡片已隐藏 · 配置", "All cards hidden · Configure"),
                                )
                                .on_click(cx.listener(
                                    move |ui, _, _, cx| {
                                        ui.navigate(Page::Settings, cx);
                                        ui.section = crate::settings::Section::Workspace;
                                        ui.edit_sidebar(cx, |a| {
                                            a.sidebar.expanded[group as usize + 2] = true
                                        });
                                    },
                                )),
                            )
                        })
                })),
        )
    }
}
