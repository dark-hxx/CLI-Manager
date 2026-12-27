//! 上下文构成卡片：总量为真实用量，各分类为估算。
use super::{
    live::{magenta, track, yellow},
    *,
};
use crate::{
    session_history::context_composition::{Composition, Item, Kind, Label, Segment},
    settings::{mix, status_bar::compact_tokens},
    subagents::CompositionState,
};

/// 悬停与展开的分类；会话切换后若不存在该分类则自然忽略。
#[derive(Default)]
pub(in crate::settings) struct CompositionFocus {
    hovered: Option<Kind>,
    expanded: Option<Kind>,
}

fn share(tokens: u64, total: u64) -> String {
    let percent = if total == 0 {
        0.
    } else {
        tokens as f64 / total as f64 * 100.
    };
    if percent > 0. && percent < 0.1 {
        "<0.1%".into()
    } else {
        format!("{percent:.1}%")
    }
}

// 长路径只显示末两段，完整路径在悬停提示中。
fn short_path(path: &str) -> String {
    let parts: Vec<_> = path.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    match parts.as_slice() {
        [.., parent, name] if parts.len() > 2 => format!("…/{parent}/{name}"),
        _ => path.into(),
    }
}

// 以明度区分相邻分类，不只依赖色相；红色留给告警。
fn color(kind: Kind, p: Theme) -> u32 {
    match kind {
        Kind::System | Kind::Inferred => p.muted,
        Kind::Tools => mix(p.panel, magenta(p), 70),
        Kind::Mcp => mix(p.text, p.blue, 70),
        Kind::Skills => yellow(p),
        Kind::Memory => mix(p.panel, p.accent, 70),
        Kind::Files => mix(p.text, p.green, 50),
        Kind::ToolResults => mix(p.panel, yellow(p), 70),
        Kind::Conversation => p.accent,
    }
}

// 推算部分用斜纹，在形状上与已识别分类区分。
fn fill(kind: Kind, p: Theme) -> gpui::Background {
    let color = rgb(color(kind, p));
    if kind == Kind::Inferred {
        gpui::pattern_slash(color, 2., 3.)
    } else {
        color.into()
    }
}

impl Workspace {
    pub(super) fn composition_total(&self) -> Option<u64> {
        match self.linked_composition() {
            CompositionState::Ready(data) => Some(data.total),
            _ => None,
        }
    }

    pub(super) fn composition_card(&self, body: Div, p: Theme, cx: &Context<Self>) -> Div {
        let message = match self.linked_composition() {
            CompositionState::Ready(data) => return self.composition_body(body, data, p, cx),
            CompositionState::Loading => self.t("正在分析上下文…", "Analyzing context…"),
            CompositionState::Failed => self.t(
                "读取上下文构成失败，可点击刷新重试",
                "Could not read context. Refresh to retry",
            ),
            CompositionState::Waiting => self.t(
                "等待会话产生请求用量",
                "Waiting for request usage from this session",
            ),
            CompositionState::Unsupported => self.t(
                "暂不支持该 CLI 的会话",
                "Sessions from this CLI are not supported",
            ),
        };
        body.child(track(p)).child(text(message, 10., p.muted))
    }

    fn kind_name(&self, kind: Kind) -> &'static str {
        match kind {
            Kind::System => self.t("系统提示", "System prompt"),
            Kind::Tools => self.t("工具定义", "Tool definitions"),
            Kind::Mcp => self.t("MCP 工具", "MCP tools"),
            Kind::Skills => "Skills",
            Kind::Memory => self.t("记忆与规则", "Memory & rules"),
            Kind::Files => self.t("文件内容", "Files"),
            Kind::ToolResults => self.t("工具结果", "Tool results"),
            Kind::Conversation => self.t("对话消息", "Messages"),
            Kind::Inferred => self.t("基础开销", "Base overhead"),
        }
    }

    fn item_name(&self, item: &Item) -> String {
        let key = match &item.label {
            Label::Text(name) => return name.to_string(),
            Label::Key(key) => *key,
        };
        match key {
            "systemPrompt" => self.t("系统提示词", "System prompt"),
            "agents" => self.t("子代理列表", "Subagent list"),
            "environment" => self.t("环境信息", "Environment"),
            "hookContext" => self.t("Hook 注入内容", "Hook context"),
            "skillListing" => self.t("Skills 清单", "Skill list"),
            "otherFiles" => self.t("其他文件", "Other files"),
            "otherTools" => self.t("其他工具", "Other tools"),
            "user" => self.t("用户消息", "User messages"),
            "assistant" => self.t("助手回复", "Assistant replies"),
            "thinking" => self.t("思考内容", "Thinking"),
            "toolCalls" => self.t("工具调用参数", "Tool call arguments"),
            "summary" => self.t("压缩摘要", "Compaction summary"),
            "images" => self.t("图片", "Images"),
            "inferred" => self.t(
                "系统提示、工具与 MCP 定义（推算）",
                "System, tools & MCP schemas (inferred)",
            ),
            "rest" => {
                return if self.lang() == crate::model::Language::English {
                    format!("{} more", item.count)
                } else {
                    format!("其余 {} 项", item.count)
                };
            }
            other => other,
        }
        .into()
    }

    fn hover_kind(&mut self, kind: Kind, on: bool, cx: &mut Context<Self>) {
        let hovered = &mut self.preferences.composition.hovered;
        // 移入新分类可能先于移出旧分类，移出时不得清掉新值。
        if on {
            *hovered = Some(kind);
        } else if *hovered == Some(kind) {
            *hovered = None;
        } else {
            return;
        }
        cx.notify();
    }

    fn toggle_kind(&mut self, kind: Kind, cx: &mut Context<Self>) {
        let expanded = &mut self.preferences.composition.expanded;
        *expanded = (*expanded != Some(kind)).then_some(kind);
        cx.notify();
    }

    fn composition_body(&self, body: Div, data: &Composition, p: Theme, cx: &Context<Self>) -> Div {
        let find = |kind: Option<Kind>| data.segments.iter().find(|s| Some(s.kind) == kind);
        let expanded = find(self.preferences.composition.expanded);
        let active = find(self.preferences.composition.hovered).or(expanded);
        let Some(focus) = active.or_else(|| default_focus(&data.segments)) else {
            return body;
        };
        let name = self.kind_name(focus.kind);
        // 始终一行，避免悬停时跳动。
        let (label, value) = if active.is_some() {
            (name, compact_tokens(focus.tokens))
        } else {
            (self.t("占用最多", "Largest share"), name.into())
        };
        let last = data.segments.len() - 1;
        let bar = row()
            .h(px(14.))
            .gap(px(1.))
            .children(data.segments.iter().enumerate().map(|(i, segment)| {
                let kind = segment.kind;
                row()
                    .id(("composition-bar", kind as usize))
                    .h_full()
                    .flex_grow((segment.tokens as f64 / data.total.max(1) as f64) as f32)
                    .flex_basis(px(0.))
                    // 首尾至少 6px，否则圆角会被压小。
                    .min_w(px(if i == 0 || i == last { 6. } else { 2. }))
                    .cursor_pointer()
                    .child(
                        gpui::div()
                            .h(px(6.))
                            .w_full()
                            .bg(fill(kind, p))
                            .when(i == 0, |el| el.rounded_l(px(3.)))
                            .when(i == last, |el| el.rounded_r(px(3.)))
                            .when(active.is_some_and(|s| s.kind != kind), |el| {
                                el.opacity(0.32)
                            }),
                    )
                    .on_hover(cx.listener(move |ui, on: &bool, _, cx| ui.hover_kind(kind, *on, cx)))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_kind(kind, cx)))
            }));
        let legend =
            gpui::div()
                .grid()
                .grid_cols(2)
                .gap_x(px(8.))
                .children(data.segments.iter().map(|segment| {
                    let kind = segment.kind;
                    let on = active.is_some_and(|s| s.kind == kind);
                    row()
                        .id(("composition-legend", kind as usize))
                        .min_w_0()
                        .h(px(18.))
                        .px(px(4.))
                        .gap(px(4.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .when(on, |el| el.bg(rgb(mix(p.panel, color(kind, p), 16))))
                        .child(dot(p.muted).size(px(6.)).bg(fill(kind, p)))
                        .child(
                            text(self.kind_name(kind), 10., if on { p.text } else { p.muted })
                                .min_w_0()
                                .flex_1()
                                .truncate(),
                        )
                        .child(text(share(segment.tokens, data.total), 10., p.text).flex_none())
                        .tooltip(p.tip(format!(
                            "{} · {} Token",
                            self.kind_name(kind),
                            segment.tokens
                        )))
                        .on_hover(
                            cx.listener(move |ui, on: &bool, _, cx| ui.hover_kind(kind, *on, cx)),
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_kind(kind, cx)))
                }));
        body.child(
            col()
                .child(
                    row()
                        .h(px(20.))
                        .gap(px(8.))
                        .child(text(label, 11., p.muted).min_w_0().flex_1().truncate())
                        .child(text(value, 11., p.text).min_w_0().truncate())
                        .child(text(share(focus.tokens, data.total), 11., p.text).flex_none()),
                )
                .child(bar),
        )
        .child(legend)
        .when_some(expanded.filter(|s| !s.items.is_empty()), |el, segment| {
            el.child(self.composition_items(segment, p, cx))
        })
        .child(text(
            if data.partial {
                self.t(
                    "总量为实际用量；日志不含系统提示与工具定义，斜纹为推算",
                    "Actual total; system prompt & tool schemas are omitted from logs (striped)",
                )
            } else {
                self.t(
                    "总量为实际用量，各分类为估算",
                    "Actual total, estimated breakdown",
                )
            },
            9.,
            p.muted,
        ))
    }

    fn composition_items(&self, segment: &Segment, p: Theme, cx: &Context<Self>) -> Div {
        let kind = segment.kind;
        let largest = segment
            .items
            .iter()
            .map(|v| v.tokens)
            .max()
            .unwrap_or(0)
            .max(1);
        col()
            .gap(px(3.))
            .child(
                row()
                    .id("composition-collapse")
                    .h(px(18.))
                    .gap(px(4.))
                    .cursor_pointer()
                    .child(dot(p.muted).size(px(6.)).bg(fill(kind, p)))
                    .child(
                        text(self.kind_name(kind), 10., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .child(icon(DOWN, 11., p.muted))
                    .tooltip(p.tip(if self.lang() == crate::model::Language::English {
                        format!("Collapse {}", self.kind_name(kind))
                    } else {
                        format!("收起{}明细", self.kind_name(kind))
                    }))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_kind(kind, cx))),
            )
            .child(
                col()
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(mix(p.panel, p.text, 3)))
                    .children(segment.items.iter().enumerate().map(|(i, item)| {
                        let full = self.item_name(item);
                        let name = if matches!(kind, Kind::Files | Kind::Memory)
                            && matches!(item.label, Label::Text(_))
                        {
                            short_path(&full)
                        } else {
                            full.clone()
                        };
                        let repeated = item.count > 1 && item.label != Label::Key("rest");
                        col()
                            .id(("composition-item", i))
                            .child(
                                row()
                                    .h(px(16.))
                                    .gap(px(4.))
                                    .child(text(name, 10., p.text).min_w_0().truncate())
                                    .when(repeated, |el| {
                                        el.child(
                                            text(format!("×{}", item.count), 10., p.muted)
                                                .flex_none(),
                                        )
                                    })
                                    .child(gpui::div().flex_1())
                                    .child(
                                        text(compact_tokens(item.tokens), 10., p.muted).flex_none(),
                                    ),
                            )
                            .child(
                                track(p).h(px(2.)).child(
                                    gpui::div()
                                        .h_full()
                                        .bg(fill(kind, p))
                                        .w(gpui::relative(item.tokens as f32 / largest as f32)),
                                ),
                            )
                            .tooltip(p.tip(format!("{full} · {} Token", item.tokens)))
                    })),
            )
    }
}

#[test]
fn shares_keep_tiny_parts_visible_and_paths_keep_two_segments() {
    assert_eq!(share(0, 0), "0.0%");
    assert_eq!(share(1, 100_000), "<0.1%");
    assert_eq!(share(255, 1000), "25.5%");
    assert_eq!(short_path(r"C:\work\app\src\main.rs"), "…/src/main.rs");
    assert_eq!(short_path("src/a.rs"), "src/a.rs");
    assert_eq!(short_path("AGENTS.md"), "AGENTS.md");
}

// 默认焦点优先展示已识别的实际内容分类，避免会话初期被推算的基础开销霸占。
fn default_focus(segments: &[Segment]) -> Option<&Segment> {
    segments
        .iter()
        .filter(|segment| segment.kind != Kind::Inferred)
        .max_by_key(|segment| segment.tokens)
        .or_else(|| segments.iter().max_by_key(|segment| segment.tokens))
}

#[test]
fn default_focus_prefers_identified_segments_over_inferred_overhead() {
    let seg = |kind, tokens| Segment {
        kind,
        tokens,
        items: Vec::new(),
    };
    let mixed = [
        seg(Kind::Files, 2_000),
        seg(Kind::Skills, 3_000),
        seg(Kind::Inferred, 46_000),
    ];
    assert_eq!(default_focus(&mixed).map(|s| s.kind), Some(Kind::Skills));
    let only_inferred = [seg(Kind::Inferred, 46_000)];
    assert_eq!(
        default_focus(&only_inferred).map(|s| s.kind),
        Some(Kind::Inferred)
    );
}
