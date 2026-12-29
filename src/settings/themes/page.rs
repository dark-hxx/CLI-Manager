//! 主题商店：按主题包分组预览，点一下就换。安装与更新仍走插件页。
use super::{super::general, Choice, Pack};
use crate::{
    settings::{Section, mix},
    style::*,
    workspace::Workspace,
};
use gpui::{Context, Div, FontWeight, div, prelude::*, px, relative, rgb};

const CARD: f32 = 220.;

impl Choice {
    /// 缩小的工作台：侧栏、一来一回的对话、代码颜色、输入框，底下是终端配色。
    fn mock(&self, line: u32) -> Div {
        let p = self.theme;
        let bar = |width: f32, color: u32| {
            div()
                .w(relative(width))
                .h(px(4.))
                .rounded_full()
                .bg(rgb(color))
        };
        let [keyword, _, function, _, string, ..] = p.syntax;
        let code = [
            (keyword, 12.),
            (function, 20.),
            (p.muted, 8.),
            (string, 26.),
        ];
        let ansi = &self.terminal.ansi;
        col()
            .w_full()
            .flex_none()
            .rounded(px(8.))
            .overflow_hidden()
            .border_1()
            .border_color(rgb(line))
            .bg(rgb(p.bg))
            .child(
                row()
                    .w_full()
                    .h(px(74.))
                    .items_stretch()
                    .child(
                        col()
                            .w(relative(0.27))
                            .p(px(6.))
                            .gap(px(5.))
                            .bg(rgb(p.rail))
                            // 裁剪只按矩形，圆角要逐块给。
                            .rounded_tl(px(7.))
                            .border_r_1()
                            .border_color(rgb(p.line))
                            .child(bar(0.6, p.muted))
                            .child(
                                row()
                                    .h(px(11.))
                                    .w_full()
                                    .px(px(4.))
                                    .rounded(px(3.))
                                    .bg(rgb(p.active))
                                    .child(bar(0.7, p.accent)),
                            )
                            .child(bar(0.8, mix(p.rail, p.text, 24)))
                            .child(bar(0.64, mix(p.rail, p.text, 24))),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .px(px(8.))
                            .py(px(6.))
                            .gap(px(5.))
                            .child(
                                row().justify_end().child(
                                    div()
                                        .w(relative(0.42))
                                        .h(px(10.))
                                        .rounded(px(4.))
                                        .bg(rgb(p.raised)),
                                ),
                            )
                            .child(bar(0.78, p.text))
                            .child(bar(0.56, p.sub))
                            .child(row().gap(px(3.)).children(code.map(|(color, width)| {
                                div().w(px(width)).h(px(4.)).rounded_full().bg(rgb(color))
                            })))
                            .child(div().flex_1())
                            .child(
                                row()
                                    .h(px(14.))
                                    .w_full()
                                    .px(px(4.))
                                    .justify_end()
                                    .rounded(px(5.))
                                    .border_1()
                                    .border_color(rgb(p.line))
                                    .bg(rgb(p.panel))
                                    .child(div().size(px(8.)).rounded_full().bg(rgb(p.primary))),
                            ),
                    ),
            )
            .child(
                row()
                    .h(px(16.))
                    .w_full()
                    .px(px(7.))
                    .gap(px(5.))
                    .bg(rgb(self.terminal.background))
                    .rounded_b(px(7.))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .children(
                        [1, 3, 2, 6, 4, 5]
                            .map(|i| div().size(px(6.)).rounded_full().bg(rgb(ansi[i]))),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .w(px(22.))
                            .h(px(3.))
                            .rounded_full()
                            .bg(rgb(self.terminal.foreground)),
                    ),
            )
    }
}

impl Workspace {
    pub(in crate::settings) fn theme_store(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let a = &self.prefs.appearance;
        let g = &a.general;
        let heading = self.settings_heading(
            self.t("主题商店", "Themes"),
            self.t(
                "每个主题包都是插件，只含颜色。选一个主题，界面、代码高亮和终端可以一起换。",
                "Theme packs are color-only plugins. Pick one to restyle the app, code and terminal.",
            ),
            p,
            cx,
        );
        let options = col()
            .child(
                general::setting(self.t("应用主题", "App theme"), "", p)
                    .child(self.theme_choice(p, cx)),
            )
            .child(general::separator(p))
            .child(
                general::setting(
                    self.t("工作台跟随主题", "Theme the workspace frame"),
                    self.t(
                        "标签栏、信息栏、右侧工具栏和文件区使用应用主题。关闭后与终端同色，显示对话时仍用应用主题。",
                        "Tabs, info bar, tool rail and files use the app theme. When off, they match the terminal, except while a conversation is shown.",
                    ),
                    p,
                )
                .child(self.preference_switch(
                    "theme-frame",
                    g.frame,
                    p,
                    |ui, _| {
                        let on = &mut ui.prefs.appearance.general.frame;
                        *on = !*on;
                    },
                    cx,
                )),
            )
            .child(general::separator(p))
            .child(
                general::setting(
                    self.t("终端使用主题配色", "Theme the terminal"),
                    self.t(
                        "关闭时终端保留自己的配色。浅色终端里，Claude Code 等程序也要换成浅色主题才看得清。",
                        "When off, the terminal keeps its own colors. On a light terminal, switch the CLI to a light theme too.",
                    ),
                    p,
                )
                .child(self.preference_switch(
                    "theme-terminal",
                    a.terminal.follows_theme(),
                    p,
                    |ui, _| {
                        let terminal = &mut ui.prefs.appearance.terminal;
                        terminal.follow_theme(!terminal.follows_theme());
                    },
                    cx,
                )),
            );
        let more = row()
            .flex_none()
            .flex_wrap()
            .gap(px(8.))
            .child(
                p.primary("theme-market")
                    .child(icon(PALETTE, 15., p.on_primary))
                    .child(self.t("获取更多主题", "Get more themes"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.browse_theme_packs(cx))),
            )
            .child(
                p.button("theme-install", self.t("从文件安装…", "Install from file…"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.leave_settings_for(Some(Section::Plugins), cx);
                        ui.plugin_import(cx);
                    })),
            );
        // 卡片外还有分组边框与内距。
        let inner = width - 2. * self.preferences.gutter - 34.;
        let packs = g
            .catalog
            .packs()
            .iter()
            .enumerate()
            .map(|(index, pack)| self.theme_pack(pack, index, inner, p, cx));
        col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(heading)
            .child(
                col()
                    .id("themes-scroll")
                    .track_scroll(&self.preferences.theme_scroll)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(self.settings_gutter())
                    .pt(px(20.))
                    .pb(px(44.))
                    .gap(px(22.))
                    .child(general::group(self.t("外观", "Appearance"), p, options))
                    .children(packs)
                    .child(more),
            )
            .child(scroll_hint(&self.preferences.theme_scroll, p))
    }

    fn theme_pack(
        &self,
        pack: &Pack,
        index: usize,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let follow = self.prefs.appearance.general.follow;
        let light = self.prefs.light;
        let count = pack.choices.len();
        let summary = match self.lang() {
            crate::model::Language::Chinese => format!("{count} 个主题 · v{}", pack.version),
            crate::model::Language::English => format!("{count} themes · v{}", pack.version),
        };
        let id = pack.id.clone();
        let title = row()
            .min_w_0()
            .gap(px(8.))
            .py(px(8.))
            .child(
                text(pack.name(self.lang()), 13., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate(),
            )
            .child(text(summary, 12., p.muted).flex_1().min_w_0().truncate())
            .child(
                p.button(("theme-pack", index), self.t("管理", "Manage"))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.leave_settings_for(Some(Section::Plugins), cx);
                        if ui.section == Section::Plugins {
                            ui.market.select(&id);
                        }
                    })),
            );
        // 只列当前会用到的深浅；跟随系统时两种都可能用到。
        let tones = [
            (true, self.t("浅色", "Light")),
            (false, self.t("深色", "Dark")),
        ];
        let sets = tones
            .into_iter()
            .filter(|(tone, _)| follow || *tone == light)
            .filter_map(|(tone, label)| {
                let choices: Vec<_> = pack
                    .choices
                    .iter()
                    .filter(|c| c.spec.light() == tone)
                    .collect();
                (!choices.is_empty()).then(|| {
                    col()
                        .gap(px(9.))
                        .pb(px(12.))
                        .child(text(label, 12., p.muted))
                        .child(
                            div()
                                .grid()
                                .grid_cols(crate::settings::palette_columns(width, CARD))
                                .gap(px(10.))
                                .children(
                                    choices
                                        .into_iter()
                                        .enumerate()
                                        .map(|(i, c)| self.theme_tile(c, (index, i), tone, p, cx)),
                                ),
                        )
                })
            })
            .collect::<Vec<_>>();
        let empty = sets.is_empty().then(|| {
            text(
                self.t(
                    "这个主题包没有当前深浅的主题，切换上面的「应用主题」可以看到。",
                    "No themes for this mode. Switch the app theme above to see them.",
                ),
                12.,
                p.muted,
            )
            .pb(px(12.))
        });
        p.settings_card()
            .px(px(16.))
            .py(px(4.))
            .child(title)
            .children(sets)
            .children(empty)
    }

    fn theme_tile(
        &self,
        choice: &Choice,
        (pack, index): (usize, usize),
        light: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> gpui::Stateful<Div> {
        let a = &self.prefs.appearance;
        let chosen = a.accent == 0 && a.general.choice(light).key == choice.key;
        let lang = self.lang();
        let key = choice.key.clone();
        col()
            .id((
                if light { "day-theme" } else { "night-theme" },
                pack * 1000 + index,
            ))
            .min_w_0()
            .p(px(9.))
            .gap(px(8.))
            .cursor_pointer()
            .rounded(px(11.))
            .border_1()
            .border_color(rgb(if chosen {
                p.primary
            } else {
                p.settings_border()
            }))
            .bg(rgb(if chosen { p.hover } else { p.panel }))
            .when(chosen, |card| card.shadow_sm())
            .hover(move |el| {
                el.bg(rgb(p.hover))
                    .border_color(rgb(if chosen { p.primary } else { p.line }))
            })
            .active(move |el| el.bg(rgb(p.pressed)))
            .child(choice.mock(p.line))
            .child(
                col()
                    .min_w_0()
                    .gap(px(2.))
                    .px(px(2.))
                    .child(
                        row()
                            .min_w_0()
                            .gap(px(4.))
                            .h(px(20.))
                            .child(
                                text(choice.name(lang), 13., p.text)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .min_w_0()
                                    .flex_1()
                                    .truncate(),
                            )
                            .when(chosen, |el| {
                                el.child(
                                    row()
                                        .size(px(17.))
                                        .flex_none()
                                        .justify_center()
                                        .bg(rgb(p.primary))
                                        .rounded_full()
                                        .child(icon(CHECK, 12., p.on_primary)),
                                )
                            }),
                    )
                    .child(
                        text(choice.note(lang), 12., p.muted)
                            .line_height(gpui::rems(18. / 16.))
                            .min_w_0(),
                    ),
            )
            .on_click(cx.listener(move |ui, _, _, cx| {
                if !ui.provider_writable(cx) {
                    return;
                }
                let a = &mut ui.prefs.appearance;
                a.general.choose(light, &key);
                a.accent = 0;
                ui.save();
                cx.notify();
            }))
    }
}
