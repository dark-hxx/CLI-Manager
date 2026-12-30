//! 对话模式的设置。它曾由附带的插件提供，首次启动时把当时的选择带过来。
use super::general::{group, separator, setting};
use crate::{plugins::bundled, settings::mix, style::*, workspace::Workspace};
use gpui::{Context, Div, FontWeight, Stateful, div, prelude::*, px, relative, rgb};
use serde::{Deserialize, Serialize};
use std::path::Path;

pub(crate) const MIN_CUSTOM_WIDTH: u16 = 520;
pub(crate) const MAX_CUSTOM_WIDTH: u16 = 3200;
pub(crate) const DEFAULT_CUSTOM_WIDTH: u16 = 1160;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChatWidth {
    Narrow,
    #[default]
    Standard,
    Wide,
    Custom,
}

impl ChatWidth {
    /// 根据可用窗格宽度与自定义值计算内容栏最大宽度。
    pub(crate) fn resolve(self, pane: f32, custom_width: u16) -> f32 {
        match self {
            Self::Narrow => {
                if pane <= 0. {
                    820.
                } else {
                    (pane * 0.84).clamp(820., 980.)
                }
            }
            Self::Standard => {
                if pane <= 0. {
                    860.
                } else {
                    (pane * 0.86).clamp(860., 1560.)
                }
            }
            Self::Wide => {
                if pane > 0. {
                    pane
                } else {
                    1560.
                }
            }
            Self::Custom => f32::from(custom_width.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH)),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ProcessDensity {
    Concise,
    #[default]
    Standard,
    Detailed,
}

impl ProcessDensity {
    pub(crate) fn shows_thinking(self) -> bool {
        self != Self::Concise
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "ConversationWire", into = "ConversationWire")]
pub(crate) struct Conversation {
    pub enabled: bool,
    /// 没有手动切换过的终端默认显示对话。
    pub start: bool,
    /// 对话栏整体阅读宽度。
    pub width: ChatWidth,
    /// 自定义宽度（像素，仅在 `width == ChatWidth::Custom` 时使用）。
    pub custom_width: u16,
    /// 工具与思考信息密度（整合原 thinking 开关）。
    pub density: ProcessDensity,
    /// 进入对话视图时临时收起右侧实时统计栏。
    pub focus_hide_stats: bool,
    /// 全部任务完成且本轮空闲时自动隐藏底部任务栏。
    pub auto_hide_done_tasks: bool,
    pub pet: bool,
    /// 工作途中发送的消息先排队；关闭后插队。
    pub queue: bool,
}

impl Default for Conversation {
    fn default() -> Self {
        Self {
            enabled: true,
            start: true,
            width: ChatWidth::default(),
            custom_width: DEFAULT_CUSTOM_WIDTH,
            density: ProcessDensity::default(),
            focus_hide_stats: false,
            auto_hide_done_tasks: false,
            pet: true,
            queue: true,
        }
    }
}

/// 兼容旧版 `thinking: bool` 读写与缺省字段补全的序列化桥接层。
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
struct ConversationWire {
    enabled: bool,
    start: bool,
    width: ChatWidth,
    custom_width: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    density: Option<ProcessDensity>,
    thinking: bool,
    focus_hide_stats: bool,
    auto_hide_done_tasks: bool,
    pet: bool,
    queue: bool,
}

impl Default for ConversationWire {
    fn default() -> Self {
        Self {
            enabled: true,
            start: true,
            width: ChatWidth::default(),
            custom_width: DEFAULT_CUSTOM_WIDTH,
            density: None,
            thinking: true,
            focus_hide_stats: false,
            auto_hide_done_tasks: false,
            pet: true,
            queue: true,
        }
    }
}

impl From<ConversationWire> for Conversation {
    fn from(w: ConversationWire) -> Self {
        let density = w.density.unwrap_or(if w.thinking {
            ProcessDensity::Standard
        } else {
            ProcessDensity::Concise
        });
        Self {
            enabled: w.enabled,
            start: w.start,
            width: w.width,
            custom_width: w.custom_width.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH),
            density,
            focus_hide_stats: w.focus_hide_stats,
            auto_hide_done_tasks: w.auto_hide_done_tasks,
            pet: w.pet,
            queue: w.queue,
        }
    }
}

impl From<Conversation> for ConversationWire {
    fn from(v: Conversation) -> Self {
        Self {
            enabled: v.enabled,
            start: v.start,
            width: v.width,
            custom_width: v.custom_width.clamp(MIN_CUSTOM_WIDTH, MAX_CUSTOM_WIDTH),
            density: Some(v.density),
            thinking: v.density.shows_thinking(),
            focus_hide_stats: v.focus_hide_stats,
            auto_hide_done_tasks: v.auto_hide_done_tasks,
            pet: v.pet,
            queue: v.queue,
        }
    }
}

impl Conversation {
    /// 新开的终端先显示对话。
    pub(crate) fn starts(self) -> bool {
        self.enabled && self.start
    }

    /// 从插件带过来的选择；没装过插件时返回 None。停用或卸载过的保持关闭。
    pub(crate) fn from_plugin(data: &Path) -> Option<Self> {
        let old = bundled::former(data)?;
        let read = |key: &str| {
            old.values
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true)
        };
        let density = if read("showThinking") {
            ProcessDensity::Standard
        } else {
            ProcessDensity::Concise
        };
        Some(Self {
            enabled: old.enabled,
            start: read("startInChat"),
            density,
            pet: read("showPet"),
            queue: read("queueWhileBusy"),
            ..Default::default()
        })
    }
}

#[test]
fn it_is_on_by_default_and_saved_only_once_touched() -> anyhow::Result<()> {
    use super::Appearance;
    let mut a: Appearance = serde_json::from_str("{}")?;
    assert_eq!(a.conversation(), Conversation::default());
    assert!(a.conversation().starts());
    assert!(serde_json::to_value(&a)?.get("conversation").is_none());

    // 以后新增的开关，旧设置里没有时用默认值。
    a.conversation_mut().pet = false;
    let mut raw = serde_json::to_value(&a)?;
    raw["conversation"].as_object_mut().unwrap().remove("queue");
    let a: Appearance = serde_json::from_value(raw)?;
    assert!(!a.conversation().pet && a.conversation().queue);
    Ok(())
}

#[test]
fn width_density_and_legacy_thinking_round_trip_cleanly() -> anyhow::Result<()> {
    use super::Appearance;
    // 旧版仅记录 thinking: false 时无损升级为 Concise。
    let legacy: Appearance = serde_json::from_str(r#"{"conversation":{"thinking":false}}"#)?;
    assert_eq!(legacy.conversation().density, ProcessDensity::Concise);
    assert!(!legacy.conversation().density.shows_thinking());
    assert_eq!(legacy.conversation().width, ChatWidth::Standard);
    assert!(!legacy.conversation().focus_hide_stats);
    assert!(!legacy.conversation().auto_hide_done_tasks);

    let legacy_on: Appearance = serde_json::from_str(r#"{"conversation":{"thinking":true}}"#)?;
    assert_eq!(legacy_on.conversation().density, ProcessDensity::Standard);

    // 写回同步保留 thinking 兼容字段，并完整往返新字段。
    let mut edited: Appearance = serde_json::from_str("{}")?;
    {
        let conv = edited.conversation_mut();
        conv.width = ChatWidth::Narrow;
        conv.density = ProcessDensity::Detailed;
        conv.focus_hide_stats = true;
        conv.auto_hide_done_tasks = true;
    }
    let json = serde_json::to_value(&edited)?;
    assert_eq!(json["conversation"]["thinking"], serde_json::json!(true));
    assert_eq!(json["conversation"]["density"], serde_json::json!("detailed"));
    assert_eq!(json["conversation"]["width"], serde_json::json!("narrow"));

    let restored: Appearance = serde_json::from_value(json)?;
    assert_eq!(restored.conversation(), edited.conversation());

    edited.conversation_mut().density = ProcessDensity::Concise;
    let concise_json = serde_json::to_value(&edited)?;
    assert_eq!(
        concise_json["conversation"]["thinking"],
        serde_json::json!(false)
    );

    let custom: Appearance =
        serde_json::from_str(r#"{"conversation":{"width":"custom","custom_width":9999}}"#)?;
    assert_eq!(custom.conversation().width, ChatWidth::Custom);
    assert_eq!(custom.conversation().custom_width, MAX_CUSTOM_WIDTH);
    let too_narrow: Appearance =
        serde_json::from_str(r#"{"conversation":{"width":"custom","custom_width":100}}"#)?;
    assert_eq!(too_narrow.conversation().custom_width, MIN_CUSTOM_WIDTH);
    Ok(())
}

fn choice_card(id: (&'static str, usize), title: &str, on: bool, p: Theme) -> Stateful<Div> {
    col()
        .id(id)
        .flex_1()
        .min_w_0()
        .gap(px(6.))
        .border_1()
        .rounded_lg()
        .p(px(12.))
        .bg(rgb(if on { p.hover } else { p.nav }))
        .border_color(rgb(if on { p.accent } else { p.line }))
        .cursor_pointer()
        .hover(move |s| s.border_color(rgb(p.accent)))
        .child(
            row()
                .gap(px(6.))
                .child(
                    text(title.to_owned(), 13., p.text)
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex_1()
                        .min_w_0(),
                )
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
}

fn stacked_block(title: &str, description: &str, p: Theme, content: Div) -> Div {
    col()
        .min_w_0()
        .py(px(12.))
        .gap(px(10.))
        .child(
            col()
                .gap(px(4.))
                .child(text(title.to_owned(), 13., p.text).font_weight(FontWeight::MEDIUM))
                .child(
                    text(description.to_owned(), 12., p.muted).line_height(gpui::rems(18. / 16.)),
                ),
        )
        .child(content)
}

fn option_grid(cols: usize, cards: Vec<Stateful<Div>>) -> Div {
    let count = cards.len();
    let mut iter = cards.into_iter();
    col().gap(px(8.)).children((0..count).step_by(cols).map(|_| {
        let mut line = row().items_stretch().gap(px(9.));
        for _ in 0..cols {
            if let Some(card) = iter.next() {
                line = line.child(card);
            }
        }
        line
    }))
}

impl Workspace {
    fn conversation_switch(
        &self,
        id: &'static str,
        (title, description): (&'static str, &'static str),
        field: fn(&mut Conversation) -> &mut bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let on = *field(&mut self.prefs.appearance.conversation());
        setting(title, description, p).child(self.preference_switch(
            id,
            on,
            p,
            move |ui, _| *field(ui.prefs.appearance.conversation_mut()) = !on,
            cx,
        ))
    }

    pub(super) fn conversation_settings(&self, width: f32, p: Theme, cx: &Context<Self>) -> Div {
        let conv = self.prefs.appearance.conversation();
        let width_cols = if width < 520. {
            1
        } else if width < 900. {
            2
        } else {
            4
        };
        let density_cols = if width < 560. { 1 } else { 3 };
        let general = col().child(self.conversation_switch(
            "conversation-enabled",
            (
                self.t("启用对话模式", "Enable conversation mode"),
                self.t(
                    "用对话方式查看和操作 Claude Code、Codex 与 Antigravity CLI 终端。关闭后只显示终端，不影响正在运行的 CLI。",
                    "Read and drive Claude Code, Codex and Antigravity CLI terminals as a conversation. When off, only the terminal is shown and running CLIs are not affected.",
                ),
            ),
            |v| &mut v.enabled,
            p,
            cx,
        ));
        let page = col().gap(px(20.)).min_w_0();
        if !conv.enabled {
            return page.child(group(self.t("基本", "General"), p, general));
        }

        let custom_share = ((f32::from(conv.custom_width) - f32::from(MIN_CUSTOM_WIDTH))
            / (1800. - f32::from(MIN_CUSTOM_WIDTH)))
        .clamp(0., 1.)
            * 0.68
            + 0.28;
        let custom_desc = if self.lang() == crate::model::Language::Chinese {
            format!("当前 {}px · 拖动对话栏左缘竖线调节", conv.custom_width)
        } else {
            format!(
                "{}px · drag the left edge handle in chat",
                conv.custom_width
            )
        };
        let width_cards: Vec<_> = [
            (
                ChatWidth::Narrow,
                self.t("窄 · 专注", "Narrow · Focus"),
                self.t(
                    "最大 980px · 收拢行宽，适合长文阅读",
                    "Up to 980px · tighter line length for reading",
                )
                .to_owned(),
                0.44,
            ),
            (
                ChatWidth::Standard,
                self.t("标准 · 适中", "Standard"),
                self.t(
                    "最大 1560px · 兼顾正文与代码块展示",
                    "Up to 1560px · balanced prose and code blocks",
                )
                .to_owned(),
                0.72,
            ),
            (
                ChatWidth::Wide,
                self.t("宽 · 铺满", "Wide · Full"),
                self.t(
                    "铺满左右 · 充分利用整个对话窗格",
                    "Full pane width · fills the available space",
                )
                .to_owned(),
                1.0,
            ),
            (
                ChatWidth::Custom,
                self.t("自定义", "Custom"),
                custom_desc,
                custom_share,
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (variant, title, desc, share))| {
            let on = conv.width == variant;
            let bar_ink = if on {
                mix(p.bg, p.accent, 65)
            } else {
                mix(p.bg, p.muted, 45)
            };
            let bar = |ratio: f32| {
                div()
                    .h(px(3.5))
                    .w(relative((share * ratio).min(1.0)))
                    .rounded_full()
                    .bg(rgb(bar_ink))
            };
            let preview = col()
                .w_full()
                .h(px(36.))
                .rounded(px(6.))
                .bg(rgb(p.bg))
                .border_1()
                .border_color(rgb(p.line))
                .items_center()
                .justify_center()
                .gap(px(4.))
                .px(px(10.))
                .child(bar(1.0))
                .child(bar(0.84))
                .child(bar(0.64));
            choice_card(("conv-width", index), title, on, p)
                .child(preview)
                .child(text(desc, 11.5, p.muted).line_height(px(17.)))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if !ui.provider_writable(cx) {
                        return;
                    }
                    ui.prefs.appearance.conversation_mut().width = variant;
                    ui.remeasure_chats();
                    ui.save();
                    cx.notify();
                }))
        })
        .collect();

        let density_cards: Vec<_> = [
            (
                ProcessDensity::Concise,
                self.t("精简", "Concise"),
                self.t(
                    "隐藏思考过程与常规工具明细，仅保留最终答复、关键变更与失败提示。",
                    "Hides thinking and routine steps; keeps final replies, key changes and failures.",
                ),
            ),
            (
                ProcessDensity::Standard,
                self.t("标准", "Standard"),
                self.t(
                    "默认折叠思考与已完成轮次，合并同类工具步骤，保持清晰节奏。",
                    "Collapses thinking and finished turns, and groups adjacent steps cleanly.",
                ),
            ),
            (
                ProcessDensity::Detailed,
                self.t("详细", "Detailed"),
                self.t(
                    "默认展开思考过程、工具步骤组与历史轮次，展示更多输出与 Diff 预览。",
                    "Expands thinking, tool groups and turn details with longer output and diff previews.",
                ),
            ),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, (variant, title, desc))| {
            let on = conv.density == variant;
            choice_card(("conv-density", index), title, on, p)
                .child(text(desc, 11.5, p.muted).line_height(px(17.)))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if !ui.provider_writable(cx) {
                        return;
                    }
                    ui.prefs.appearance.conversation_mut().density = variant;
                    ui.remeasure_chats();
                    ui.save();
                    cx.notify();
                }))
        })
        .collect();

        let focus_hide = setting(
            self.t(
                "进入对话时自动收起右侧统计栏",
                "Auto-hide stats panel in conversation",
            ),
            self.t(
                "停留在实时统计面板且聚焦对话时临时收起右栏，不影响终端视图或文件/Git 面板。",
                "Temporarily collapses the right live-stats panel while focused on a conversation without affecting terminals or Files/Git.",
            ),
            p,
        )
        .child(self.preference_switch(
            "conversation-focus-hide-stats",
            conv.focus_hide_stats,
            p,
            move |ui, _| {
                ui.prefs.appearance.conversation_mut().focus_hide_stats = !conv.focus_hide_stats;
                ui.preferences.chat_stats_override = None;
            },
            cx,
        ));

        page.child(group(
            self.t("基本", "General"),
            p,
            general
                .child(separator(p))
                .child(self.conversation_switch(
                    "conversation-start",
                    (
                        self.t("默认显示对话", "Start in conversation"),
                        self.t(
                            "只影响还没有手动切换过的终端，随时可在右上角切换。",
                            "Applies to terminals you have not switched yourself. Switch at any time in the top right corner.",
                        ),
                    ),
                    |v| &mut v.start,
                    p,
                    cx,
                )),
        ))
        .child(group(
            self.t("布局与宽度", "Layout & width"),
            p,
            col()
                .child(stacked_block(
                    self.t("对话栏宽度", "Conversation width"),
                    self.t(
                        "调节居中对话栏的最大阅读宽度；在对话左缘拖动渐变竖线可直接切换为自定义宽度。",
                        "Sets the maximum width of the conversation column; drag the gradient handle on its left edge to customize.",
                    ),
                    p,
                    option_grid(width_cols, width_cards),
                ))
                .child(separator(p))
                .child(focus_hide),
        ))
        .child(group(
            self.t("过程与信息密度", "Process density"),
            p,
            stacked_block(
                self.t("工具与思考展示密度", "Tool & thinking detail level"),
                self.t(
                    "控制思考过程、工具步骤折叠策略、命令输出与成果卡的默认详略程度。",
                    "Controls default visibility and detail level for thinking, tool step groups, outputs and turn outcomes.",
                ),
                p,
                option_grid(density_cols, density_cards),
            ),
        ))
        .child(group(
            self.t("显示与交互", "Display & interaction"),
            p,
            col()
                .child(self.conversation_switch(
                    "conversation-auto-hide-tasks",
                    (
                        self.t(
                            "任务全部完成后自动收起任务栏",
                            "Auto-hide task bar when all done",
                        ),
                        self.t(
                            "当本轮任务全部完成且已空闲时隐藏输入框上方的任务进度条。",
                            "Hides the task progress bar above the input box once every task finishes and the turn is idle.",
                        ),
                    ),
                    |v| &mut v.auto_hide_done_tasks,
                    p,
                    cx,
                ))
                .child(separator(p))
                .child(self.conversation_switch(
                    "conversation-pet",
                    (
                        self.t("显示像素小宠物", "Show the pixel companion"),
                        self.t(
                            "在输入框上散步，工作时推着状态胶囊走，需要你回答时招手。",
                            "Walks on the input box, pushes the status pill while the CLI works and waves when it needs an answer.",
                        ),
                    ),
                    |v| &mut v.pet,
                    p,
                    cx,
                ))
                .child(separator(p))
                .child(self.conversation_switch(
                    "conversation-queue",
                    (
                        self.t("工作途中发送的消息先排队", "Queue messages sent during a turn"),
                        self.t(
                            "本轮结束后按顺序发出。关闭后会立即交给 CLI。",
                            "Sends them in order after the turn ends. When off, they go to the CLI right away.",
                        ),
                    ),
                    |v| &mut v.queue,
                    p,
                    cx,
                )),
        ))
    }
}
