//! 对话模式设置页的「统一实时预览」与「固定 5 槽位外置状态条配置器」。
use super::{
    conversation::{
        ChatWidth, Conversation, DEFAULT_FOOTER_SLOTS, FOOTER_SLOTS, FooterCategory, FooterItem,
        MIN_CUSTOM_WIDTH, ProcessDensity,
    },
    general::{group, separator, setting},
    mix,
};
use crate::{
    conversation::{context_pie, preview_sprite},
    model::{Language, Tool},
    style::*,
    workspace::Workspace,
};
use gpui::{
    BoxShadow, Context, Div, FontWeight, Stateful, div, point, prelude::*, px, relative, rgb, rgba,
};

fn slot_title(slot: usize, chinese: bool) -> &'static str {
    match (slot, chinese) {
        (0, true) => "左 1",
        (0, false) => "Left 1",
        (1, true) => "左 2",
        (1, false) => "Left 2",
        (2, true) => "右 1",
        (2, false) => "Right 1",
        (3, true) => "右 2",
        (3, false) => "Right 2",
        (_, true) => "右 3",
        (_, false) => "Right 3",
    }
}

fn slot_align_note(slot: usize, chinese: bool) -> &'static str {
    match (slot, chinese) {
        (0 | 1, true) => "左侧胶囊",
        (0 | 1, false) => "Left pill",
        (_, true) => "右侧胶囊",
        (_, false) => "Right pill",
    }
}

fn warn_amber(p: Theme) -> u32 {
    if p.light_surface() {
        0xb45309
    } else {
        0xe5a93c
    }
}

impl Workspace {
    /// 「设置 → 对话模式」整页布局：固定顶部实时预览 + 下方独立滚动表单。
    pub(super) fn conversation_page(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        let conv = self.prefs.appearance.conversation();
        let inner = (width - 2. * self.preferences.gutter).max(0.);
        let heading = self.settings_heading(
            self.section_name(super::Section::Conversation),
            self.t(
                "用对话方式使用终端里的 CLI，在这里设置默认视图、底部状态栏、栏宽、信息密度与交互，所有改动均可上方实时预览。",
                "Use CLIs in your terminals as a conversation. Configure the bottom bar, width, detail level and interaction with live preview above.",
            ),
            p,
            cx,
        );
        let body = col()
            .id("conv-settings-body")
            .track_scroll(&self.preferences.conv_scroll)
            .overflow_y_scroll()
            .px(self.settings_gutter())
            .pt(px(18.))
            .pb(px(44.))
            .min_w_0()
            .min_h_0()
            .flex_1()
            .child(self.conversation_settings(inner, p, cx));
        col()
            .flex_1()
            .min_h_0()
            .child(heading)
            .when(conv.enabled, |el| {
                el.child(self.conversation_preview_dock(conv, p, cx))
            })
            .child(body)
    }

    /// 吸顶在表单上方的实时预览区（可收起/展开）。
    fn conversation_preview_dock(&self, conv: Conversation, p: Theme, cx: &Context<Self>) -> Div {
        let collapsed = self.preferences.conv_preview_collapsed;
        let chinese = self.lang() == Language::Chinese;
        let width_tag = match conv.width {
            ChatWidth::Narrow => self.t("窄栏", "Narrow"),
            ChatWidth::Standard => self.t("标准宽", "Standard"),
            ChatWidth::Wide => self.t("铺满", "Full"),
            ChatWidth::Custom => self.t("自定义宽", "Custom"),
        };
        let density_tag = match conv.density {
            ProcessDensity::Concise => self.t("精简过程", "Concise"),
            ProcessDensity::Standard => self.t("标准过程", "Standard"),
            ProcessDensity::Detailed => self.t("详细过程", "Detailed"),
        };
        let queue_tag = if conv.queue {
            self.t("工作中排队", "Queue while busy")
        } else {
            self.t("工作中插队", "Jump in while busy")
        };
        let summary = format!("{width_tag} · {density_tag} · {queue_tag}");

        let header = row()
            .w_full()
            .min_w_0()
            .gap(px(8.))
            .child(icon("Eye", 13., p.accent))
            .child(
                text(self.t("实时预览", "Live preview"), 12.5, p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                text(summary, 11., p.muted)
                    .px(px(7.))
                    .py(px(1.5))
                    .rounded_full()
                    .bg(rgb(mix(p.panel, p.text, 5))),
            )
            .child(div().flex_1())
            .when(!collapsed, |el| {
                el.child(
                    text(
                        self.t("点击预览底部槽位可直接更换", "Click any footer slot to edit"),
                        11.,
                        p.muted,
                    )
                    .flex_none(),
                )
            })
            .child(
                row()
                    .id("conv-preview-toggle")
                    .h(px(24.))
                    .px(px(8.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(icon(
                        if collapsed { "ChevronDown" } else { "ChevronUp" },
                        12.,
                        p.sub,
                    ))
                    .child(text(
                        if collapsed {
                            self.t("展开预览", "Show preview")
                        } else {
                            self.t("收起预览", "Hide preview")
                        },
                        11.5,
                        p.sub,
                    ))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.preferences.conv_preview_collapsed =
                            !ui.preferences.conv_preview_collapsed;
                        cx.notify();
                    })),
            );

        let mut dock = col()
            .flex_none()
            .w_full()
            .min_w_0()
            .px(self.settings_gutter())
            .py(px(10.))
            .gap(px(8.))
            .bg(rgb(mix(p.bg, p.panel, 50)))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(header);
        if !collapsed {
            dock = dock.child(self.conversation_preview_canvas(conv, chinese, p, cx));
        }
        dock
    }

    fn conversation_preview_canvas(
        &self,
        conv: Conversation,
        chinese: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        // 反映对话栏宽度设置。
        let share = match conv.width {
            ChatWidth::Narrow => 0.60,
            ChatWidth::Standard => 0.80,
            ChatWidth::Wide => 1.0,
            ChatWidth::Custom => {
                let t = ((f32::from(conv.custom_width) - f32::from(MIN_CUSTOM_WIDTH))
                    / (1800. - f32::from(MIN_CUSTOM_WIDTH)))
                .clamp(0., 1.);
                0.52 + t * 0.46
            }
        };

        // 模拟对话气泡 + 过程密度联动。
        let user_bubble = row().w_full().justify_end().child(
            text(
                self.t(
                    "给对话模式底部加上 tok/s 与可配置状态条",
                    "Add tok/s and customizable footer slots to chat",
                ),
                11.,
                p.text,
            )
            .px(px(9.))
            .py(px(4.))
            .rounded(px(9.))
            .bg(rgb(mix(p.bg, p.accent, 14)))
            .border_1()
            .border_color(rgb(mix(p.line, p.accent, 25))),
        );

        let process_block = match conv.density {
            ProcessDensity::Concise => None,
            ProcessDensity::Standard => Some(
                row()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(7.))
                    .bg(rgb(mix(p.bg, p.text, 4)))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(icon("ChevronRight", 10., p.muted))
                    .child(
                        text(
                            self.t(
                                "思考 2.4s · 已完成 3 个步骤（读取、编辑、测试）",
                                "Thought 2.4s · 3 steps completed (read, edit, test)",
                            ),
                            10.5,
                            p.muted,
                        )
                        .truncate(),
                    ),
            ),
            ProcessDensity::Detailed => Some(
                col()
                    .w_full()
                    .gap(px(3.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .bg(rgb(mix(p.bg, p.text, 4)))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(
                        text(
                            self.t(
                                "思考 · 按输出增量与时间锚点计算 tok/s，自动扣除工具执行耗时…",
                                "Thinking · Compute tok/s from output deltas excluding tool execution wait…",
                            ),
                            10.5,
                            p.muted,
                        )
                        .truncate(),
                    )
                    .child(
                        row()
                            .gap(px(10.))
                            .child(
                                row()
                                    .gap(px(3.))
                                    .child(icon(CHECK, 10., p.green))
                                    .child(text(self.t("读取 log.rs", "Read log.rs"), 10.5, p.sub)),
                            )
                            .child(
                                row()
                                    .gap(px(3.))
                                    .child(icon(CHECK, 10., p.green))
                                    .child(text(
                                        self.t("编辑 footer.rs", "Edit footer.rs"),
                                        10.5,
                                        p.sub,
                                    ))
                                    .child(text("+42", 10., p.green))
                                    .child(text("-8", 10., p.red)),
                            ),
                    ),
            ),
        };

        let ai_reply = col()
            .w_full()
            .min_w_0()
            .gap(px(4.))
            .children(process_block)
            .child(
                text(
                    self.t(
                        "已完成底部 5 槽位外置状态条与设置页联动预览。",
                        "Added the 5-slot external footer bar and live settings preview.",
                    ),
                    11.,
                    p.text,
                )
                .truncate(),
            );

        // 任务栏（受 auto_hide_done_tasks 控制）与像素小宠物（受 pet 控制）。
        let top_bar_shown = !conv.auto_hide_done_tasks || conv.pet;
        let composer_top = top_bar_shown.then(|| {
            row()
                .w_full()
                .min_w_0()
                .h(px(18.))
                .px(px(10.))
                .items_end()
                .children((!conv.auto_hide_done_tasks).then(|| {
                    row()
                        .gap(px(4.))
                        .px(px(7.))
                        .py(px(1.5))
                        .rounded_t(px(6.))
                        .bg(rgb(mix(p.panel, p.green, 10)))
                        .border_t_1()
                        .border_l_1()
                        .border_r_1()
                        .border_color(rgb(mix(p.line, p.green, 35)))
                        .child(icon(CHECK, 10., p.green))
                        .child(text(
                            self.t("任务已完成 3/3", "All 3/3 tasks done"),
                            10.,
                            p.sub,
                        ))
                }))
                .child(div().flex_1())
                .children(conv.pet.then(|| {
                    div()
                        .w(px(26.))
                        .h(px(16.))
                        .mr(px(8.))
                        .mb(px(-1.))
                        .child(preview_sprite(Tool::Claude, 1.5))
                }))
        });

        let has_footer_context = conv.footer_slots.iter().any(|item| {
            matches!(
                item,
                FooterItem::ContextWindow | FooterItem::ContextRemaining | FooterItem::ContextExact
            )
        });

        // 真实样式迷你输入卡。
        let composer_card = col()
            .w_full()
            .min_w_0()
            .px(px(10.))
            .py(px(7.))
            .gap(px(6.))
            .rounded(px(12.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(mix(p.line, p.accent, 40)))
            .child(
                text(
                    self.t(
                        "下一步要做什么…（回车发送 · Shift+回车换行 · @ 引用文件）",
                        "What's next? (Enter to send · Shift+Enter for a new line · @ for files)",
                    ),
                    11.,
                    p.muted,
                )
                .truncate(),
            )
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .gap(px(5.))
                    .child(icon("CirclePlus", 14., p.muted))
                    .when(conv.quick_template_button, |el| {
                        el.child(
                            row()
                                .p(px(2.5))
                                .rounded(px(5.))
                                .bg(rgb(mix(p.panel, p.accent, 14)))
                                .child(icon("BookOpen", 12.5, p.accent)),
                        )
                    })
                    .child(
                        row()
                            .h(px(20.))
                            .px(px(if conv.compact_mode_badge { 4. } else { 6. }))
                            .gap(px(3.))
                            .rounded_full()
                            .bg(rgb(mix(p.panel, p.text, 5)))
                            .child(icon("ShieldCheck", 11.5, warn_amber(p)))
                            .when(!conv.compact_mode_badge, |el| {
                                el.child(text("Bypass permissions", 10.5, p.sub))
                            }),
                    )
                    .child(div().flex_1())
                    .when(!has_footer_context, |el| {
                        el.child(text("63%", 10.5, p.muted))
                    })
                    .child(
                        text("GPT-6.3 Astra", 11., p.sub)
                            .font_weight(FontWeight::MEDIUM)
                            .truncate(),
                    )
                    .child(text("High ⌄", 10.5, p.muted).flex_none())
                    .child(
                        text(
                            if conv.queue {
                                self.t("排队", "Queue")
                            } else {
                                self.t("插队", "Jump")
                            },
                            9.5,
                            p.muted,
                        )
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(rgb(mix(p.panel, p.text, 6))),
                    )
                    .child(
                        row()
                            .size(px(21.))
                            .flex_none()
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(p.primary))
                            .child(icon("ArrowUp", 12., p.on_primary)),
                    ),
            );

        // 5 固定槽位外置条预览（点击任意槽位即打开对应槽位选择器）。
        let footer_preview = self.preview_footer_strip(conv, chinese, p, cx);

        let chat_col = col()
            .w(relative(share))
            .min_w(px(260.))
            .mx_auto()
            .gap(px(6.))
            .child(user_bubble)
            .child(ai_reply)
            .child(
                col()
                    .w_full()
                    .min_w_0()
                    .children(composer_top)
                    .child(composer_card)
                    .child(footer_preview),
            );

        // 右侧模拟统计边栏（受 focus_hide_stats 控制）。
        let stats_sidebar = (!conv.focus_hide_stats).then(|| {
            col()
                .w(px(116.))
                .flex_none()
                .h_full()
                .p(px(8.))
                .gap(px(6.))
                .border_l_1()
                .border_color(rgb(p.line))
                .bg(rgb(mix(p.bg, p.panel, 60)))
                .child(
                    row()
                        .gap(px(4.))
                        .child(icon("BarChart3", 11., p.accent))
                        .child(
                            text(self.t("实时统计", "Live stats"), 10.5, p.text)
                                .font_weight(FontWeight::SEMIBOLD),
                        ),
                )
                .child(
                    col()
                        .p(px(6.))
                        .gap(px(3.))
                        .rounded(px(6.))
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.line))
                        .child(text("Token 128.4K", 9.5, p.sub))
                        .child(
                            div()
                                .w_full()
                                .h(px(3.5))
                                .rounded_full()
                                .bg(rgb(mix(p.panel, p.text, 12)))
                                .child(
                                    div()
                                        .w(relative(0.63))
                                        .h_full()
                                        .rounded_full()
                                        .bg(rgb(p.accent)),
                                ),
                        )
                        .child(text(self.t("上下文 63%", "Context 63%"), 9.5, p.muted)),
                )
                .child(
                    col()
                        .p(px(6.))
                        .gap(px(3.))
                        .rounded(px(6.))
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.line))
                        .child(text(self.t("分支 clim-gpui", "clim-gpui"), 9.5, p.muted))
                        .child(text(self.t("缓存命中 88%", "Cache 88%"), 9.5, p.green)),
                )
        });

        row()
            .w_full()
            .min_w_0()
            .items_stretch()
            .rounded(px(12.))
            .overflow_hidden()
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(p.line))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .px(px(14.))
                    .py(px(10.))
                    .child(chat_col),
            )
            .children(stats_sidebar)
    }

    fn preview_footer_strip(
        &self,
        conv: Conversation,
        chinese: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let slots = conv.footer_slots;
        let selected = self.preferences.conv_footer_slot;
        let mono = self.prefs.appearance.mono_font().to_owned();
        let light = p.light_surface();
        let pill_bg = if light {
            p.panel
        } else {
            mix(p.panel, p.bg, 30)
        };
        let pill_border = mix(p.line, p.bg, if light { 25 } else { 20 });
        let divider_color = mix(p.panel, p.text, 12);
        let neutral_ink = mix(p.sub, p.text, 20);
        let hover_bg = mix(p.panel, p.text, 6);

        let render_slot = |slot: usize, item: FooterItem| -> Stateful<Div> {
            let active = selected == Some(slot);
            let hidden = item == FooterItem::Hidden;
            let base = row()
                .id(("conv-preview-slot", slot))
                .h(px(18.))
                .min_w_0()
                .gap(px(4.))
                .px(px(5.))
                .rounded_full()
                .border_1()
                .border_color(if active {
                    rgb(p.accent).into()
                } else if hidden {
                    rgb(mix(p.panel, p.line, 75)).into()
                } else {
                    rgba(0x00000000)
                })
                .when(active, |el| el.bg(rgb(mix(p.panel, p.accent, 10))))
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(hover_bg)).border_color(rgb(p.accent)))
                .tooltip(p.tip(format!(
                    "{} · {}（{}）",
                    slot_title(slot, chinese),
                    item.label(chinese),
                    self.t("点击配置此槽位", "Click to configure this slot")
                )))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.preferences.conv_footer_slot =
                        if ui.preferences.conv_footer_slot == Some(slot) {
                            None
                        } else {
                            Some(slot)
                        };
                    cx.notify();
                }));

            match item {
                FooterItem::Hidden => base.child(
                    text(format!("+ {}", slot_title(slot, chinese)), 10., p.muted).opacity(0.65),
                ),
                FooterItem::ContextWindow => base
                    .child(context_pie(Some(63), neutral_ink, p))
                    .child(text("63%", 10.5, neutral_ink).font_family(mono.clone())),
                FooterItem::ContextRemaining | FooterItem::ContextExact => base
                    .child(icon(item.icon(), 10.5, neutral_ink))
                    .child(text(item.sample(chinese), 10.5, neutral_ink).font_family(mono.clone())),
                FooterItem::GitDiff => base
                    .child(
                        text("+42", 10.5, p.green)
                            .font_family(mono.clone())
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        text("-8", 10.5, p.red)
                            .font_family(mono.clone())
                            .font_weight(FontWeight::MEDIUM),
                    ),
                FooterItem::OutputSpeed => base
                    .child(icon(item.icon(), 10.5, p.muted))
                    .child(text(item.sample(chinese), 10.5, p.sub).font_family(mono.clone())),
                FooterItem::CacheRate => base
                    .child(icon(item.icon(), 10.5, p.green))
                    .child(text(item.sample(chinese), 10.5, p.sub).font_family(mono.clone())),
                FooterItem::ActiveSubagents | FooterItem::Environment | FooterItem::TaskProgress => {
                    base.child(icon(item.icon(), 10.5, p.blue))
                        .child(text(item.sample(chinese), 10.5, p.blue).font_family(mono.clone()))
                }
                FooterItem::GitBranch
                | FooterItem::SessionTokens
                | FooterItem::InputOutputTokens
                | FooterItem::SessionCost
                | FooterItem::ProjectToday
                | FooterItem::GitDirtyFiles
                | FooterItem::TurnCount
                | FooterItem::ToolCalls
                | FooterItem::SessionDuration
                | FooterItem::TurnDuration
                | FooterItem::SessionId => base
                    .child(icon(item.icon(), 10.5, p.muted))
                    .child(
                        text(item.sample(chinese), 10.5, p.sub)
                            .font_family(mono.clone())
                            .truncate(),
                    ),
                _ => base
                    .child(icon(item.icon(), 10.5, p.muted))
                    .child(text(item.sample(chinese), 10.5, p.sub).truncate()),
            }
        };

        let make_pill = |slot_indices: &[usize]| -> Div {
            let mut pill = row()
                .h(px(24.))
                .min_w_0()
                .px(px(6.))
                .gap(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rgb(pill_border))
                .bg(rgb(pill_bg))
                .when(light, |el| {
                    el.shadow(vec![BoxShadow {
                        color: rgba(0x0000000a).into(),
                        offset: point(px(0.), px(1.)),
                        blur_radius: px(2.),
                        spread_radius: px(0.),
                        inset: false,
                    }])
                });
            for (idx, &slot) in slot_indices.iter().enumerate() {
                if idx > 0 {
                    pill = pill.child(
                        div()
                            .w(px(1.))
                            .h(px(10.))
                            .flex_none()
                            .bg(rgb(divider_color)),
                    );
                }
                pill = pill.child(render_slot(slot, slots[slot]));
            }
            pill
        };

        row()
            .w_full()
            .min_w_0()
            .mt(px(6.))
            .px(px(2.))
            .child(make_pill(&[0, 1]).min_w_0())
            .child(div().flex_1().min_w(px(10.)))
            .child(make_pill(&[2, 3, 4]).flex_none())
    }

    /// 设置页中的「底部输入框与状态栏」分组（5 固定槽位 + 分类选择器 + 2 个卡内细节开关）。
    pub(super) fn conversation_footer_group(
        &self,
        conv: Conversation,
        width: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let chinese = self.lang() == Language::Chinese;
        let selected = self.preferences.conv_footer_slot;
        let slot_cols = if width < 540. {
            1
        } else if width < 820. {
            3
        } else {
            5
        };

        let slot_cards: Vec<Stateful<Div>> = (0..FOOTER_SLOTS)
            .map(|slot| {
                let item = conv.footer_slots[slot];
                let active = selected == Some(slot);
                let hidden = item == FooterItem::Hidden;
                col()
                    .id(("conv-slot-card", slot))
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.))
                    .p(px(10.))
                    .rounded_lg()
                    .border_1()
                    .bg(rgb(if active { p.hover } else { p.nav }))
                    .border_color(rgb(if active { p.accent } else { p.line }))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(rgb(p.accent)))
                    .child(
                        row()
                            .gap(px(4.))
                            .child(
                                text(slot_title(slot, chinese), 11., if active { p.accent } else { p.muted })
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(slot_align_note(slot, chinese), 10., p.muted)
                                    .flex_1()
                                    .truncate(),
                            )
                            .child(icon(
                                if active { "ChevronUp" } else { "ChevronDown" },
                                11.,
                                if active { p.accent } else { p.muted },
                            )),
                    )
                    .child(
                        row()
                            .gap(px(5.))
                            .min_w_0()
                            .child(icon(
                                item.icon(),
                                12.5,
                                if hidden { p.muted } else { p.accent },
                            ))
                            .child(
                                text(
                                    item.label(chinese),
                                    12.,
                                    if hidden { p.muted } else { p.text },
                                )
                                .font_weight(FontWeight::MEDIUM)
                                .min_w_0()
                                .flex_1()
                                .truncate(),
                            ),
                    )
                    .child(
                        text(
                            if hidden {
                                self.t("点击挑选组件", "Click to assign")
                            } else {
                                item.sample(chinese)
                            },
                            11.,
                            p.muted,
                        )
                        .truncate(),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        ui.preferences.conv_footer_slot =
                            if ui.preferences.conv_footer_slot == Some(slot) {
                                None
                            } else {
                                Some(slot)
                            };
                        cx.notify();
                    }))
            })
            .collect();

        let slot_grid = {
            let count = slot_cards.len();
            let mut iter = slot_cards.into_iter();
            col().gap(px(8.)).children((0..count).step_by(slot_cols).map(|_| {
                let mut line = row().items_stretch().gap(px(8.));
                for _ in 0..slot_cols {
                    if let Some(card) = iter.next() {
                        line = line.child(card);
                    }
                }
                line
            }))
        };

        let picker = selected.map(|slot| self.footer_slot_picker(conv, slot, width, chinese, p, cx));

        let header_actions = row()
            .gap(px(8.))
            .items_center()
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        text(
                            self.t("外置双微胶囊 · 5 个固定槽位", "External micro-pills · 5 fixed slots"),
                            13.,
                            p.text,
                        )
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        text(
                            self.t(
                                "点击任一槽位（或点击上方预览胶囊）即可从 22 种真实指标中挑选；左右分作两组胶囊，全设为隐藏时自动收起。",
                                "Click any slot (or click the preview pills above) to pick from 22 live metrics in left & right pills; hides automatically when all are hidden.",
                            ),
                            12.,
                            p.muted,
                        )
                        .line_height(gpui::rems(18. / 16.)),
                    ),
            )
            .child(
                p.button("conv-footer-reset", self.t("恢复默认", "Reset defaults"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if !ui.provider_writable(cx) {
                            return;
                        }
                        ui.prefs.appearance.conversation_mut().footer_slots = DEFAULT_FOOTER_SLOTS;
                        ui.save();
                        cx.notify();
                    })),
            )
            .child(
                p.button("conv-footer-clear", self.t("全部隐藏", "Hide all"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if !ui.provider_writable(cx) {
                            return;
                        }
                        ui.prefs.appearance.conversation_mut().footer_slots =
                            [FooterItem::Hidden; FOOTER_SLOTS];
                        ui.save();
                        cx.notify();
                    })),
            );

        let compact_switch = setting(
            self.t(
                "审批模式仅显示带色盾牌图标",
                "Compact permission badge (icon only)",
            ),
            self.t(
                "开启后收起「Bypass permissions」等文字，仅以不同色调的盾牌图标表示模式，悬停查看完整名称。",
                "Hides the permission text label inside the input card and keeps a color-coded shield icon with full name on hover.",
            ),
            p,
        )
        .child(self.preference_switch(
            "conversation-compact-mode",
            conv.compact_mode_badge,
            p,
            move |ui, _| {
                ui.prefs.appearance.conversation_mut().compact_mode_badge =
                    !conv.compact_mode_badge;
            },
            cx,
        ));

        let template_switch = setting(
            self.t(
                "输入框显示提示词模板快捷按钮",
                "Show quick prompt templates button",
            ),
            self.t(
                "在输入框左下角「+」旁增加快捷按钮，一键弹出并填入常用提示词模板。",
                "Adds a quick shortcut next to '+' in the input bar to open and insert prompt templates.",
            ),
            p,
        )
        .child(self.preference_switch(
            "conversation-quick-templates",
            conv.quick_template_button,
            p,
            move |ui, _| {
                ui.prefs.appearance.conversation_mut().quick_template_button =
                    !conv.quick_template_button;
            },
            cx,
        ));

        group(
            self.t("底部输入框与状态栏", "Composer & footer bar"),
            p,
            col()
                .child(
                    col()
                        .min_w_0()
                        .py(px(12.))
                        .gap(px(10.))
                        .child(header_actions)
                        .child(slot_grid)
                        .children(picker),
                )
                .child(separator(p))
                .child(compact_switch)
                .child(separator(p))
                .child(template_switch),
        )
    }

    fn footer_slot_picker(
        &self,
        conv: Conversation,
        slot: usize,
        width: f32,
        chinese: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let current = conv.footer_slots[slot];
        let cols = if width < 560. {
            1
        } else if width < 920. {
            2
        } else {
            3
        };

        let mut panel = col()
            .w_full()
            .min_w_0()
            .p(px(12.))
            .gap(px(12.))
            .rounded(px(10.))
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(mix(p.line, p.accent, 45)))
            .child(
                row()
                    .gap(px(8.))
                    .items_center()
                    .child(icon("SlidersHorizontal", 13., p.accent))
                    .child(
                        text(
                            format!(
                                "{} · {}",
                                self.t("配置槽位", "Configure slot"),
                                slot_title(slot, chinese)
                            ),
                            12.5,
                            p.text,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(div().flex_1())
                    .child(
                        p.button("conv-slot-hide", self.t("设为隐藏", "Set hidden"))
                            .when(current == FooterItem::Hidden, |el| el.opacity(0.5))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                ui.prefs.appearance.conversation_mut().footer_slots[slot] =
                                    FooterItem::Hidden;
                                ui.save();
                                cx.notify();
                            })),
                    )
                    .child(
                        p.icon_button("conv-slot-close", "X")
                            .tooltip(p.tip(self.t("收起选择面板", "Close picker")))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.preferences.conv_footer_slot = None;
                                cx.notify();
                            })),
                    ),
            );

        for category in FooterCategory::ALL {
            let items: Vec<FooterItem> = FooterItem::ALL
                .iter()
                .copied()
                .filter(|item| item.category() == Some(category))
                .collect();
            let cards: Vec<Stateful<Div>> = items
                .into_iter()
                .enumerate()
                .map(|(i, item)| {
                    let on = current == item;
                    let used_elsewhere = conv
                        .footer_slots
                        .iter()
                        .enumerate()
                        .find(|&(other, &v)| other != slot && v == item)
                        .map(|(other, _)| slot_title(other, chinese));
                    col()
                        .id(("conv-footer-opt", (category as usize) * 32 + i))
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .p(px(9.))
                        .rounded(px(8.))
                        .border_1()
                        .bg(rgb(if on { p.hover } else { p.panel }))
                        .border_color(rgb(if on { p.accent } else { p.line }))
                        .cursor_pointer()
                        .hover(move |s| s.border_color(rgb(p.accent)))
                        .child(
                            row()
                                .gap(px(5.))
                                .min_w_0()
                                .child(icon(item.icon(), 12., if on { p.accent } else { p.sub }))
                                .child(
                                    text(item.label(chinese), 12., p.text)
                                        .font_weight(FontWeight::MEDIUM)
                                        .flex_1()
                                        .min_w_0()
                                        .truncate(),
                                )
                                .child(
                                    text(item.sample(chinese), 10.5, p.muted)
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(rgb(mix(p.panel, p.text, 6)))
                                        .flex_none(),
                                )
                                .when(on, |el| el.child(icon(CHECK, 12., p.accent))),
                        )
                        .child(
                            row()
                                .gap(px(6.))
                                .min_w_0()
                                .child(
                                    text(item.description(chinese), 11., p.muted)
                                        .flex_1()
                                        .min_w_0()
                                        .line_height(px(15.5)),
                                )
                                .when_some(used_elsewhere, |el, where_used| {
                                    el.child(
                                        text(
                                            if chinese {
                                                format!("已在{where_used}")
                                            } else {
                                                format!("In {where_used}")
                                            },
                                            10.,
                                            p.accent,
                                        )
                                        .flex_none(),
                                    )
                                }),
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !ui.provider_writable(cx) {
                                return;
                            }
                            ui.prefs.appearance.conversation_mut().footer_slots[slot] = item;
                            ui.save();
                            cx.notify();
                        }))
                })
                .collect();

            let count = cards.len();
            let mut iter = cards.into_iter();
            let grid = col().gap(px(7.)).children((0..count).step_by(cols).map(|_| {
                let mut line = row().items_stretch().gap(px(7.));
                for _ in 0..cols {
                    if let Some(card) = iter.next() {
                        line = line.child(card);
                    } else {
                        line = line.child(div().flex_1());
                    }
                }
                line
            }));

            panel = panel.child(
                col()
                    .gap(px(6.))
                    .child(
                        text(category.label(chinese), 11.5, p.sub)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(grid),
            );
        }

        panel
    }
}
