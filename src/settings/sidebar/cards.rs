use super::*;
use crate::{
    settings::palettes::{mix, ratio},
    workspace::Page,
};

// 终端配色的 rail 与底色相同，编辑器的当前行、标签条和代码块要用它分层。
// 编辑器只用 primary 画文字选区，这里换成终端的选区色。
fn document_colors(mut p: Theme, selection: u32) -> Theme {
    p.rail = p.raised;
    p.primary = selection;
    p.on_primary = if ratio(selection, p.text) >= 3. {
        p.text
    } else if ratio(selection, 0) > ratio(selection, 0xffffff) {
        0
    } else {
        0xffffff
    };
    p
}

#[test]
fn document_selection_stays_readable_on_every_terminal_preset() {
    for (name, palette) in crate::settings::terminal::preview_presets() {
        let (bg, fg) = (palette.background, palette.foreground);
        let mut base = Theme::new(ratio(bg, 0) > ratio(bg, 0xffffff));
        (base.bg, base.rail, base.text) = (bg, bg, fg);
        base.raised = mix(bg, fg, 8);
        let p = document_colors(base, palette.selection);
        assert_ne!(p.rail, p.bg, "{name}");
        assert_eq!(p.primary, palette.selection, "{name}");
        assert!(ratio(p.primary, p.on_primary) >= 3., "{name}");
    }
}

impl Workspace {
    pub(super) fn skin_colors(&self, id: usize) -> [u32; 3] {
        match id {
            1 => [0x0a0a0a, 0xececec, 0x3dd68c],
            2 => [0xfbf4e8, 0x2e2418, 0x2f8797],
            3 => [0xfff2e4, 0x331d12, 0xc77a1d],
            4 => [0xf8efe1, 0x2b251d, 0x4f8790],
            5 => [0xf6eadc, 0x30251c, 0x596f9c],
            _ if self.framed() => {
                let p = self.frame_theme();
                [p.bg, p.text, p.accent]
            }
            _ => {
                let t = self.prefs.appearance.terminal_palette(self.prefs.light);
                [t.background, t.foreground, t.ansi[6]]
            }
        }
    }

    pub(crate) fn side_theme(&self) -> Theme {
        match self.prefs.appearance.sidebar.skin {
            0 => self.frame_theme(),
            skin => self.surface_theme(self.skin_colors(skin)),
        }
    }

    /// 外框是否使用应用主题：开启了「工作台跟随主题」，或桌面上显示的是对话。
    fn framed(&self) -> bool {
        self.prefs.appearance.general.frame || self.chat_framed()
    }

    /// 标签栏、信息栏、分屏边框和文件区。不用应用主题时与终端同色。
    pub(crate) fn frame_theme(&self) -> Theme {
        if self.framed() {
            self.prefs.appearance.theme(self.prefs.light)
        } else {
            self.terminal_theme()
        }
    }

    /// 信息栏及其卡片的底色与文字。
    pub(crate) fn frame_colors(&self) -> (u32, u32) {
        if self.framed() {
            let p = self.frame_theme();
            (p.bg, p.text)
        } else {
            let t = self.prefs.appearance.terminal_palette(self.prefs.light);
            (t.background, t.foreground)
        }
    }

    pub(crate) fn terminal_theme(&self) -> Theme {
        let t = self.prefs.appearance.terminal_palette(self.prefs.light);
        self.surface_theme([t.background, t.foreground, t.ansi[6]])
    }

    pub(crate) fn document_theme(&self) -> Theme {
        let a = &self.prefs.appearance;
        let selection = if self.framed() {
            a.general.terminal(self.prefs.light).selection
        } else {
            a.terminal_palette(self.prefs.light).selection
        };
        document_colors(self.frame_theme(), selection)
    }

    fn surface_theme(&self, [bg, fg, accent]: [u32; 3]) -> Theme {
        let light = ratio(bg, 0) > ratio(bg, 0xffffff);
        let mut p = Theme::new(light);
        p.classic = self.prefs.appearance.general.classic;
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
        p.raised = mix(bg, fg, 8);
        p.line = mix(bg, fg, 15);
        p.hover = mix(bg, fg, 10);
        p.pressed = mix(bg, fg, 16);
        p.text = fg;
        p.sub = mix(bg, fg, 85);
        p.muted = mix(bg, fg, 70);
        p.accent = accent;
        p.active = mix(bg, accent, 19);
        p.primary = accent;
        p.primary_hover = mix(accent, fg, 16);
        p.on_primary = if ratio(accent, 0) > ratio(accent, 0xffffff) {
            0
        } else {
            0xffffff
        };
        p
    }
    fn stats_card(&self, group: Group, id: usize, p: Theme, cx: &Context<Self>) -> Div {
        if group == Group::Stats && (id < 6 || id == 8) {
            return self.live_card(id, p, cx);
        }
        let title = self.side_title(group, id);
        let symbol = match group {
            Group::Stats if id == 6 => symbols::LAYERS,
            Group::Stats => symbols::GIT,
            Group::Resources => [
                symbols::SERVER,
                symbols::CPU,
                symbols::DATA,
                symbols::GLOBE,
                symbols::FILES,
                symbols::LAYERS,
                symbols::STATS,
            ]
            .get(id)
            .copied()
            .unwrap_or(symbols::STATS),
        };
        let tint = if group == Group::Resources {
            p.green
        } else {
            symbol.color(p)
        };
        let glyph = p.status(symbol, 14., tint);
        let summary = match (group, id) {
            (Group::Resources, 5) => self.preferences.stats.gpu.map(|n| format!("{n}%")),
            (Group::Resources, 1) => Some(self.info_value(6)),
            (Group::Resources, 2) => self.preferences.stats.physical.map(|(used, total)| {
                let gib = 1_073_741_824.;
                format!("{:.1} / {:.1} GiB", used as f64 / gib, total as f64 / gib)
            }),
            _ => None,
        };
        let body = p
            .panel_card(false)
            .rounded(px(12.))
            .p(px(12.))
            .gap(px(7.))
            .child(
                row()
                    .gap(px(8.))
                    .mb(px(2.))
                    .child(
                        row()
                            .size(px(24.))
                            .flex_none()
                            .justify_center()
                            .rounded(px(6.))
                            .bg(rgb(mix(p.panel, tint, 10)))
                            .child(glyph),
                    )
                    .child(
                        text(
                            title,
                            12.,
                            if matches!(group, Group::Resources) {
                                tint
                            } else {
                                p.text
                            },
                        )
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::BOLD),
                    )
                    .when_some(summary, |header, summary| {
                        header.child(gpui::div().flex_1()).child(
                            text(summary, 10., tint)
                                .min_w_0()
                                .truncate()
                                .px(px(7.))
                                .py(px(3.))
                                .rounded_md()
                                .bg(rgb(mix(p.panel, tint, 9)))
                                .border_1()
                                .border_color(rgb(mix(p.panel, tint, 32))),
                        )
                    }),
            );
        let line = |label: &str, value: String| {
            row()
                .gap(px(7.))
                .border_t_1()
                .border_color(rgb(mix(p.panel, p.text, 9)))
                .pt(px(6.))
                .child(text(label, 11., p.muted).flex_1().min_w_0().truncate())
                .child(
                    text(value, 12., p.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .max_w(px(145.))
                        .truncate(),
                )
        };
        match (group, id) {
            (Group::Stats, 6) => {
                let count = self
                    .active()
                    .map(|id| self.linked_agent_count(id))
                    .unwrap_or(0);
                body.child(line(
                    self.t("活跃子代理", "Active subagents"),
                    count.to_string(),
                ))
                .children([("Claude Code", 0), ("Codex", 1)].map(|(name, i)| {
                    line(
                        &format!("{name} Hook"),
                        if self.prefs.appearance.notifications.bridges[i] {
                            self.t("开", "On")
                        } else {
                            self.t("关", "Off")
                        }
                        .to_owned(),
                    )
                }))
            }
            (Group::Stats, 7) => {
                let changes = self
                    .linked_usage()
                    .map(|u| u.changes.as_slice())
                    .unwrap_or_default();
                body.when(changes.is_empty(), |e| {
                    e.child(text(
                        self.t(
                            "暂无关联会话的文件变更记录",
                            "No file edits in linked session",
                        ),
                        12.,
                        p.muted,
                    ))
                })
                .children(changes.iter().rev().enumerate().map(|(i, path)| {
                    text(path, 12., p.text)
                        .id(("change-file", i))
                        .truncate()
                        .tooltip(p.tip(path.clone()))
                }))
            }
            (Group::Resources, _) => self.resource_metrics(body, id, p, cx),
            _ => body,
        }
    }

    pub(crate) fn side_name(&self) -> &'static str {
        match self.preferences.side_view {
            SideView::Stats => self.t("实时统计", "Live stats"),
            SideView::Resources => self.t("系统资源监控", "System resources"),
        }
    }
    pub(super) fn skinned(&self, mut p: Theme) -> Theme {
        if self.prefs.appearance.sidebar.skin == 1 {
            p.panel = 0x121212;
            p.line = 0x303030;
            p.accent = 0x55cee5;
            p.green = 0x3dd68c;
            p.muted = 0x9da1a7;
            p.red = 0xf46668;
            p.blue = 0x619afa;
        }
        p
    }

    pub(crate) fn stats_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let view = self.preferences.side_view;
        let p = self.skinned(p);
        self.with_metrics_header(col().flex_1().min_h_0(), p, cx)
            .child(
                col()
                    .id(("stats-scroll", view as usize))
                    .overflow_y_scroll()
                    .min_h_0()
                    .flex_1()
                    .p(px(8.))
                    .child(self.side_cards(view, p, cx)),
            )
    }

    pub(super) fn side_cards(&self, view: SideView, p: Theme, cx: &Context<Self>) -> Div {
        let sidebar = &self.prefs.appearance.sidebar;
        let (group, list) = match view {
            SideView::Stats => (Group::Stats, &sidebar.stats),
            SideView::Resources => (Group::Resources, &sidebar.resources),
        };
        let empty = !list.iter().any(|x| x.1);
        col()
            .flex_none()
            .gap(px(8.))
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
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.navigate(Page::Settings, cx);
                        ui.section = crate::settings::Section::Workspace;
                        ui.edit_sidebar(cx, |a| a.sidebar.expanded[group as usize + 2] = true);
                    })),
                )
            })
    }
}
