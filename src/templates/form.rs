use super::*;
use crate::{editor::provider::code::Slot, settings::mix};
use gpui::{MouseButton, MouseDownEvent, Stateful, rgba};

pub(super) fn star_amber(p: Theme) -> u32 {
    if p.light_surface() {
        0xc97b10
    } else {
        0xf5b942
    }
}

pub(super) fn category_icon(category: &str) -> &'static str {
    let lower = category.trim().to_lowercase();
    if lower.contains("规划") || lower.contains("plan") {
        "Zap"
    } else if lower.contains("排查")
        || lower.contains("核对")
        || lower.contains("审查")
        || lower.contains("review")
        || lower.contains("debug")
    {
        "Search"
    } else if lower.contains("验证")
        || lower.contains("验收")
        || lower.contains("测试")
        || lower.contains("verify")
        || lower.contains("test")
    {
        "ShieldCheck"
    } else if lower.contains("交付")
        || lower.contains("收口")
        || lower.contains("发布")
        || lower.contains("deliver")
        || lower.contains("release")
    {
        "Package"
    } else if lower.contains("git") {
        "GitBranch"
    } else if lower.contains("嵌入")
        || lower.contains("硬件")
        || lower.contains("embedded")
        || lower.contains("mcu")
    {
        "Cpu"
    } else if lower.contains("数据") || lower.contains("db") || lower.contains("sql") {
        "Database"
    } else if lower.contains("服务")
        || lower.contains("部署")
        || lower.contains("ops")
        || lower.contains("server")
    {
        "Server"
    } else if lower.contains("自定") || lower.contains("custom") {
        "Pin"
    } else {
        LAYERS
    }
}

pub(super) fn subtle_icon_button(
    id: impl Into<gpui::ElementId>,
    glyph: &'static str,
    color: u32,
    size: f32,
    icon_size: f32,
    p: Theme,
) -> Stateful<Div> {
    row()
        .id(id)
        .size(px(size))
        .justify_center()
        .rounded(px(7.))
        .cursor_pointer()
        .flex_none()
        .hover(move |s| s.bg(rgb(p.hover)))
        .active(move |s| s.bg(rgb(p.pressed)))
        .child(p.home(glyph, icon_size, color))
}

pub(super) fn action_icon_button(
    id: impl Into<gpui::ElementId>,
    glyph: &'static str,
    color: u32,
    highlighted: bool,
    highlight_color: u32,
    danger: bool,
    size: f32,
    icon_size: f32,
    p: Theme,
) -> Stateful<Div> {
    let border = if highlighted {
        mix(p.panel, highlight_color, 45)
    } else {
        mix(p.panel, p.text, 12)
    };
    let bg = if highlighted {
        mix(p.panel, highlight_color, 14)
    } else {
        mix(p.panel, p.text, 4)
    };
    let hover_bg = if danger {
        mix(p.panel, p.red, 14)
    } else if highlighted {
        mix(p.panel, highlight_color, 22)
    } else {
        p.hover
    };
    let hover_border = if danger {
        mix(p.panel, p.red, 40)
    } else if highlighted {
        mix(p.panel, highlight_color, 60)
    } else {
        p.muted
    };
    row()
        .id(id)
        .size(px(size))
        .justify_center()
        .rounded(px(7.))
        .flex_none()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(bg))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover_bg)).border_color(rgb(hover_border)))
        .active(move |s| s.bg(rgb(p.pressed)))
        .child(if highlighted {
            icon(glyph, icon_size, highlight_color)
        } else {
            p.home(glyph, icon_size, color)
        })
}

pub(super) fn direct_send_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    enabled: bool,
    p: Theme,
) -> Stateful<Div> {
    let bg = mix(p.panel, p.blue, if p.light_surface() { 11 } else { 14 });
    let border = mix(p.panel, p.blue, 36);
    let hover_bg = mix(p.panel, p.blue, if p.light_surface() { 18 } else { 24 });
    row()
        .id(id)
        .h(px(24.))
        .px(px(7.))
        .gap(px(3.))
        .rounded(px(6.))
        .flex_none()
        .border_1()
        .border_color(rgb(border))
        .bg(rgb(bg))
        .text_size(px(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(p.blue))
        .child(icon("Zap", 11.5, star_amber(p)))
        .child(label)
        .when(!enabled, |el| el.opacity(0.35).cursor_default())
        .when(enabled, |el| {
            el.cursor_pointer()
                .hover(move |s| s.bg(rgb(hover_bg)).border_color(rgb(p.blue)))
                .active(move |s| s.bg(rgb(p.pressed)))
        })
}

pub(super) fn scope_pill(key: Key, item: &Template, label: &str, p: Theme) -> Div {
    let (bg, fg) = if matches!(key, Key::Session { .. }) {
        (mix(p.panel, p.green, 12), p.green)
    } else if item.project.is_some() {
        (mix(p.panel, p.blue, 11), p.blue)
    } else {
        (mix(p.panel, p.text, 6), p.sub)
    };
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.5))
        .rounded(px(5.))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .max_w(px(176.))
        .truncate()
        .child(label.to_owned())
}

pub(super) fn category_pill(label: &str, p: Theme) -> Div {
    row()
        .flex_none()
        .gap(px(4.))
        .px(px(7.))
        .py(px(1.5))
        .rounded_full()
        .bg(rgb(mix(p.panel, p.text, 5)))
        .border_1()
        .border_color(rgb(p.line))
        .text_color(rgb(p.sub))
        .text_size(px(11.))
        .max_w(px(124.))
        .child(p.home(category_icon(label), 11., p.sub))
        .child(div().min_w_0().truncate().child(label.to_owned()))
}

pub(super) fn use_count_pill(count: u32, lang: Language, p: Theme) -> Div {
    let label = if lang == Language::Chinese {
        format!("已用 {count}")
    } else {
        format!("Used {count}")
    };
    div()
        .flex_none()
        .px(px(7.))
        .py(px(1.5))
        .rounded_full()
        .bg(rgb(mix(p.panel, p.green, 12)))
        .border_1()
        .border_color(rgb(mix(p.panel, p.green, 34)))
        .text_color(rgb(p.green))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .child(label)
}

pub(super) fn tag_pill(tag: &str, p: Theme) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(rgb(mix(p.panel, p.text, 4)))
        .text_color(rgb(p.muted))
        .text_size(px(10.5))
        .max_w(px(96.))
        .truncate()
        .child(tag.to_owned())
}

impl Workspace {
    pub(super) fn template_field_input(
        &self,
        field: Field,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let Some(line) = self.templates.line(field) else {
            return div();
        };
        let active = self.templates.focus == Some(field);
        let search = field == Field::Search;
        let blank = line.query.is_empty();
        let area = row()
            .id(("template-field", field as usize))
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .gap(px(6.))
            .px(px(9.))
            .rounded(px(7.))
            .border_1()
            .border_color(rgb(if active { p.accent } else { p.line }))
            .bg(rgb(p.bg))
            .cursor_text()
            .overflow_hidden()
            .when(!active, |el| el.hover(move |s| s.border_color(rgb(p.muted))))
            .when(search, |el| el.child(p.home(SEARCH, 14., p.muted)))
            .when(search && !active, |el| {
                el.tooltip(p.tip(self.t(
                    "Ctrl+F 搜索，↑ ↓ 选择，Enter 编辑",
                    "Ctrl+F to search, ↑ ↓ to select, Enter to edit",
                )))
            })
            .when(active, |el| {
                el.child(self.text_input(self.line_input(line, hint), p, cx))
            })
            .when(!active, |el| {
                el.child(
                    text(
                        if blank { hint } else { line.query.as_str() },
                        13.,
                        if blank { p.muted } else { p.text },
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
            })
            .when(search && !blank, |el| {
                el.child(
                    subtle_icon_button("clear-template-query", CROSS, p.muted, 22., 13., p)
                        .tooltip(p.tip(self.t("清空搜索", "Clear search")))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|ui, _, window, cx| {
                            cx.stop_propagation();
                            window.focus(&ui.focus, cx);
                            if let Some(line) = ui.templates.line_mut(Field::Search) {
                                *line = Line::default();
                            }
                            ui.templates.reset_results();
                            if ui.quick_target().is_some() {
                                ui.templates.quick_cursor =
                                    ui.quick_items().first().map(|(id, _)| *id);
                            }
                            ui.templates.focus(Some(Field::Search));
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, e: &MouseDownEvent, window, cx| {
                    if !search && ui.templates.pending.is_some() {
                        return;
                    }
                    window.focus(&ui.focus, cx);
                    if ui.templates.focus != Some(field) {
                        ui.preedit.clear();
                        if let Some(line) = ui.templates.line_mut(field) {
                            line.press(e.position);
                        }
                    }
                    ui.templates.focus(Some(field));
                    cx.notify();
                }),
            );
        row().flex_none().min_w_0().child(area)
    }

    fn template_pin_toggle(&self, p: Theme, cx: &Context<Self>) -> Stateful<Div> {
        let pinned = self.templates.pinned;
        let locked = self.templates.pending.is_some();
        let amber = star_amber(p);
        row()
            .id("template-form-pin")
            .h(px(26.))
            .px(px(8.))
            .gap(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(if pinned { mix(p.panel, amber, 50) } else { p.line }))
            .bg(rgb(if pinned { mix(p.panel, amber, 14) } else { p.bg }))
            .text_color(rgb(if pinned { amber } else { p.sub }))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .when(!locked, |el| {
                el.cursor_pointer()
                    .hover(move |s| s.border_color(rgb(p.muted)))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.templates.pinned = !ui.templates.pinned;
                        ui.templates.error = None;
                        cx.notify();
                    }))
            })
            .child(icon(
                if pinned { "StarFilled" } else { "Star" },
                13.,
                if pinned { amber } else { p.muted },
            ))
            .child(if pinned {
                self.t("已收藏常用", "Starred")
            } else {
                self.t("收藏常用", "Star")
            })
            .tooltip(p.tip(self.t(
                "收藏后在列表和「常用」分组中置顶显示",
                "Star to keep this template at the top",
            )))
    }

    fn template_scope_control(&self, p: Theme, cx: &Context<Self>) -> Div {
        let form = &self.templates;
        let locked = form.id.is_some() || form.pending.is_some();
        let current_project = self.project_id();
        let active_tab = self.template_session();
        let project_scope = Scope::Project(match form.scope {
            Scope::Project(id) => id,
            _ => current_project,
        });
        let session_scope = active_tab
            .zip(current_project)
            .map(|(tab, project)| Scope::Session { tab, project });
        let options: [(Scope, &'static str, bool, Option<&'static str>); 3] = [
            (
                Scope::Global,
                self.t("全局", "Global"),
                true,
                Some(self.t("所有项目可用", "Available across all projects")),
            ),
            (
                project_scope,
                self.t("项目", "Project"),
                true,
                Some(self.t("仅在选定项目内可用", "Only available in the selected project")),
            ),
            (
                session_scope.unwrap_or(Scope::Session { tab: 0, project: 0 }),
                self.t("会话", "Session"),
                session_scope.is_some(),
                Some(if session_scope.is_some() {
                    self.t(
                        "仅当前会话可用，关闭标签后自动清除",
                        "Only for this session; cleared when the tab closes",
                    )
                } else {
                    self.t("请先在当前项目打开一个会话", "Open a session in this project first")
                }),
            ),
        ];
        p.segmented().children(options.into_iter().enumerate().map(
            |(index, (target, label, available, tip))| {
                let selected = match (index, form.scope) {
                    (0, Scope::Global) => true,
                    (1, Scope::Project(_)) => true,
                    (2, Scope::Session { .. }) => true,
                    _ => false,
                };
                let clickable = !locked && available;
                p.segment(("template-scope-seg", index), label, selected)
                    .when(!clickable && !selected, |el| el.opacity(0.45).cursor_default())
                    .when(locked && selected, |el| el.opacity(0.75).cursor_default())
                    .when_some(tip, |el, msg| el.tooltip(p.tip(msg)))
                    .when(clickable, |el| {
                        el.on_click(cx.listener(move |ui, _, _, cx| {
                            ui.preedit.clear();
                            ui.templates.change_scope(target);
                            cx.notify();
                        }))
                    })
            },
        ))
    }

    pub(super) fn template_form_body(
        &self,
        compact: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let form = &self.templates;
        let editing = form.id.is_some();
        let active_cmd = form.focus == Some(Field::Command);
        let label = |s: &'static str, required: bool| {
            row().flex_none().gap(px(3.)).child(
                text(s, 12., p.text).font_weight(FontWeight::MEDIUM),
            ).when(required, |el| el.child(text("*", 12., p.red)))
        };
        let mut categories = Vec::new();
        let mut seen = BTreeSet::new();
        let presets: [&'static str; 6] = if self.lang() == Language::Chinese {
            ["推进规划", "核对排查", "验证验收", "收口交付", "常用命令", "自定义"]
        } else {
            ["Planning", "Review", "Verify", "Deliver", "Commands", "Custom"]
        };
        for cat in self
            .template_categories(false, false)
            .into_iter()
            .chain(presets.into_iter().map(str::to_owned))
        {
            if seen.insert(cat.to_lowercase()) {
                categories.push(cat);
            }
        }
        let show_category_chips = !categories.is_empty()
            && (form.focus == Some(Field::Category)
                || form.value(Field::Category).trim().is_empty());
        let draft = form.draft();
        let show_preview = draft.has_variables()
            || matches!(form.scope, Scope::Project(None)) && !draft.command.is_empty();
        let desc_open = form.show_description
            || !form.value(Field::Description).is_empty()
            || form.focus == Some(Field::Description);
        let command_placeholder = self.t(
            "输入单行或多行命令、提示词，例如：\ncargo test --workspace",
            "Enter a single or multi-line command or prompt, e.g.\ncargo test --workspace",
        );

        col()
            .id("template-fields")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&form.form_scroll)
            .px(px(if compact { 14. } else { 20. }))
            .py(px(if compact { 12. } else { 16. }))
            .gap(px(if compact { 11. } else { 14. }))
            .child(
                col()
                    .flex_none()
                    .gap(px(6.))
                    .child(
                        row()
                            .items_start()
                            .gap(px(10.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(5.))
                                    .child(label(self.t("名称", "Name"), true))
                                    .child(self.template_field_input(
                                        Field::Name,
                                        self.t("例如：启动后端服务", "Example: Start backend"),
                                        p,
                                        cx,
                                    )),
                            )
                            .child(
                                col()
                                    .w(px(if compact { 136. } else { 172. }))
                                    .flex_none()
                                    .gap(px(5.))
                                    .child(label(self.t("分类", "Category"), false))
                                    .child(self.template_field_input(
                                        Field::Category,
                                        self.t("可选，如 推进规划", "Optional, e.g. Git"),
                                        p,
                                        cx,
                                    )),
                            ),
                    )
                    .when(show_category_chips, |el| {
                        let current_cat = form.value(Field::Category).trim();
                        el.child(
                            row()
                                .gap(px(5.))
                                .flex_wrap()
                                .child(text(self.t("分类建议:", "Categories:"), 11., p.muted))
                                .children(categories.into_iter().take(7).enumerate().map(
                                    |(idx, cat)| {
                                        let active = current_cat.eq_ignore_ascii_case(&cat);
                                        let value = cat.clone();
                                        let icon_name = category_icon(&cat);
                                        row()
                                            .id(("template-cat-chip", idx))
                                            .gap(px(4.))
                                            .px(px(7.))
                                            .py(px(2.))
                                            .rounded_full()
                                            .cursor_pointer()
                                            .border_1()
                                            .border_color(rgb(if active { p.accent } else { p.line }))
                                            .bg(rgb(if active { p.active } else { p.rail }))
                                            .text_size(px(11.))
                                            .text_color(rgb(if active { p.accent } else { p.sub }))
                                            .hover(move |s| s.border_color(rgb(p.muted)))
                                            .child(icon(
                                                icon_name,
                                                11.,
                                                if active { p.accent } else { p.sub },
                                            ))
                                            .child(cat)
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                if ui.templates.pending.is_some() {
                                                    return;
                                                }
                                                if let Some(line) =
                                                    ui.templates.line_mut(Field::Category)
                                                {
                                                    *line = Line::from_text(value.clone());
                                                }
                                                ui.templates.error = None;
                                                cx.notify();
                                            }))
                                    },
                                )),
                        )
                    }),
            )
            .child(
                col()
                    .flex_none()
                    .gap(px(5.))
                    .child(label(self.t("标签（可选）", "Tags (optional)"), false))
                    .child(self.template_field_input(
                        Field::Tags,
                        self.t(
                            "逗号或空格分隔，如 git, 方案, 排查",
                            "Comma or space separated, e.g. git, plan, debug",
                        ),
                        p,
                        cx,
                    )),
            )
            .child(
                col()
                    .flex_none()
                    .gap(px(5.))
                    .child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(label(self.t("命令 / 提示词", "Command / Prompt"), true))
                            .child(text(
                                self.t("支持多行 · Ctrl+Enter 保存", "Multi-line · Ctrl+Enter to save"),
                                11.,
                                p.muted,
                            )),
                    )
                    .child(
                        div()
                            .relative()
                            .w_full()
                            .child(self.code_box(
                                Slot::TemplateCommand,
                                &form.command_code,
                                active_cmd,
                                if compact { 92. } else { 114. },
                                p,
                                cx,
                            ))
                            .when(
                                form.command_code.raw().is_empty()
                                    && !(active_cmd && !self.preedit.is_empty()),
                                |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .top(px(5.))
                                            .left(px(14.))
                                            .right(px(12.))
                                            .child(
                                                text(command_placeholder, 12.5, p.muted)
                                                    .font_family(
                                                        crate::platform::CODE_FONT.to_owned(),
                                                    )
                                                    .line_height(px(21.)),
                                            ),
                                    )
                                },
                            ),
                    )
                    .child(
                        row()
                            .gap(px(6.))
                            .flex_wrap()
                            .child(text(self.t("插入变量", "Variables"), 11., p.muted))
                            .children(
                                [
                                    (
                                        "${projectPath}",
                                        self.t("当前项目路径", "Active project path"),
                                    ),
                                    (
                                        "${projectName}",
                                        self.t("当前项目名称", "Active project name"),
                                    ),
                                ]
                                .into_iter()
                                .enumerate()
                                .map(|(idx, (token, tip))| {
                                    row()
                                        .id(("template-var-chip", idx))
                                        .px(px(7.))
                                        .py(px(2.))
                                        .rounded(px(5.))
                                        .border_1()
                                        .border_color(rgb(p.line))
                                        .bg(rgb(p.rail))
                                        .cursor_pointer()
                                        .text_size(px(11.))
                                        .text_color(rgb(p.sub))
                                        .font_family(self.prefs.appearance.mono_font().to_owned())
                                        .hover(move |s| {
                                            s.border_color(rgb(p.accent))
                                                .text_color(rgb(p.accent))
                                                .bg(rgb(p.active))
                                        })
                                        .tooltip(p.tip(tip))
                                        .child(format!("+ {token}"))
                                        .on_click(cx.listener(move |ui, _, window, cx| {
                                            window.focus(&ui.focus, cx);
                                            ui.insert_template_variable(token, cx);
                                        }))
                                }),
                            ),
                    )
                    .when(show_preview, |el| {
                        let preview = draft.preview(&self.prefs);
                        el.child(
                            col()
                                .gap(px(4.))
                                .mt(px(2.))
                                .p(px(8.))
                                .min_w_0()
                                .overflow_hidden()
                                .rounded(px(7.))
                                .bg(rgb(p.bg))
                                .border_1()
                                .border_color(rgb(p.line))
                                .child(text(
                                    self.t("变量展开预览", "Variable preview"),
                                    11.,
                                    p.muted,
                                ))
                                .child(match preview {
                                    Ok(cmd) => text(cmd, 12., p.sub)
                                        .min_w_0()
                                        .font_family(self.prefs.appearance.mono_font().to_owned())
                                        .line_height(px(17.)),
                                    Err(err) => text(err, 12., p.red),
                                }),
                        )
                    }),
            )
            .child(
                col()
                    .flex_none()
                    .gap(px(6.))
                    .child(
                        row()
                            .justify_between()
                            .gap(px(8.))
                            .child(label(self.t("作用域", "Scope"), false))
                            .when(editing, |el| {
                                el.child(text(
                                    self.t("创建后已锁定", "Locked after creation"),
                                    11.,
                                    p.muted,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .when(compact, |el| el.flex_col().gap(px(8.)))
                            .when(!compact, |el| el.flex_row().items_center().gap(px(10.)))
                            .child(self.template_scope_control(p, cx))
                            .when(matches!(form.scope, Scope::Project(_)), |el| {
                                el.child(
                                    div()
                                        .when(!compact, |d| d.flex_1().min_w_0())
                                        .when(compact, |d| d.w_full())
                                        .child(self.template_picker(Picker::Project, p, cx)),
                                )
                            }),
                    )
                    .when_some(form.scope.tab(), |el, tab| {
                        let live = form.scope.available(self.template_session());
                        let message = if live {
                            format!(
                                "{} #{} · {}",
                                self.t("绑定会话", "Bound to session"),
                                tab,
                                self.t("仅保留至会话结束", "Cleared when tab closes")
                            )
                        } else {
                            self.t(
                                "会话已结束，不能保存到其他会话。",
                                "Session ended. Cannot save to another tab.",
                            )
                            .to_owned()
                        };
                        el.child(
                            text(message, 11.5, if live { p.sub } else { p.red })
                                .px(px(9.))
                                .py(px(6.))
                                .rounded(px(6.))
                                .bg(rgb(p.rail)),
                        )
                    }),
            )
            .child(
                col()
                    .flex_none()
                    .when(!desc_open, |el| {
                        el.child(
                            row()
                                .id("expand-template-desc")
                                .self_start()
                                .h(px(26.))
                                .px(px(8.))
                                .gap(px(4.))
                                .rounded(px(6.))
                                .cursor_pointer()
                                .text_size(px(12.))
                                .text_color(rgb(p.muted))
                                .hover(move |s| s.bg(rgb(p.hover)).text_color(rgb(p.text)))
                                .child(icon(ADD, 13., p.muted))
                                .child(self.t("添加备注（可选）", "Add note (optional)"))
                                .on_click(cx.listener(|ui, _, window, cx| {
                                    if ui.templates.pending.is_some() {
                                        return;
                                    }
                                    window.focus(&ui.focus, cx);
                                    ui.templates.show_description = true;
                                    ui.templates.focus(Some(Field::Description));
                                    cx.notify();
                                })),
                        )
                    })
                    .when(desc_open, |el| {
                        el.gap(px(5.))
                            .child(label(self.t("备注（可选）", "Note (optional)"), false))
                            .child(self.template_field_input(
                                Field::Description,
                                self.t("简短说明用途", "Short note about this template"),
                                p,
                                cx,
                            ))
                    }),
            )
    }

    pub(super) fn template_form_footer(&self, compact: bool, p: Theme, cx: &Context<Self>) -> Div {
        let form = &self.templates;
        let editing = form.id.is_some();
        let saveable = form.dirty(&self.prefs)
            && form.scope.available(self.template_session())
            && form.draft().saveable()
            && self.preedit.is_empty();
        let can_click_save = form.dirty(&self.prefs)
            && form.pending.is_none()
            && self.preedit.is_empty();

        let footer = col()
            .flex_none()
            .px(px(if compact { 14. } else { 20. }))
            .py(px(if compact { 10. } else { 12. }))
            .gap(px(8.))
            .border_t_1()
            .border_color(rgb(p.line))
            .when_some(form.error, |el, error| {
                el.child(
                    text(error, 12., p.red)
                        .line_height(px(17.))
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .bg(rgb(mix(p.panel, p.red, 9)))
                        .border_1()
                        .border_color(rgb(mix(p.panel, p.red, 22))),
                )
            });

        if let Some(pending) = form.pending {
            let (message, verb) = match pending {
                Pending::Discard(_) => (
                    self.t("放弃未保存的修改？", "Discard unsaved changes?"),
                    self.t("放弃修改", "Discard"),
                ),
                Pending::Delete(_) => (
                    self.t("确认删除此模板？", "Delete this template?"),
                    self.t("确认删除", "Delete"),
                ),
            };
            return footer.child(
                row()
                    .gap(px(8.))
                    .child(text(message, 12.5, p.text).min_w_0().flex_1())
                    .child(
                        p.button("cancel-template-confirm", self.t("取消", "Cancel"))
                            .h(px(30.))
                            .rounded(px(7.))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.templates.pending = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        p.button("confirm-template-action", verb)
                            .h(px(30.))
                            .rounded(px(7.))
                            .bg(rgb(mix(p.panel, p.red, 12)))
                            .border_color(rgb(mix(p.panel, p.red, 28)))
                            .text_color(rgb(p.red))
                            .on_click(cx.listener(|ui, _, _, cx| ui.confirm_template(cx))),
                    ),
            );
        }

        let submit_label = if editing {
            self.t("保存修改", "Save")
        } else {
            self.t("创建模板", "Create")
        };

        footer.child(
            row()
                .gap(px(8.))
                .when_some(
                    form.id.filter(|_| form.saved(&self.prefs).is_some()),
                    |el, id| {
                        el.child(
                            p.button("delete-template-modal", "")
                                .h(px(32.))
                                .px(px(10.))
                                .rounded(px(7.))
                                .bg(gpui::transparent_black())
                                .text_color(rgb(p.red))
                                .child(icon(TRASH, 14., p.red))
                                .child(self.t("删除", "Delete"))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.preedit.clear();
                                    ui.templates.picker = None;
                                    ui.templates.pending = Some(Pending::Delete(id));
                                    cx.notify();
                                })),
                        )
                    },
                )
                .child(div().flex_1())
                .child(
                    p.button("cancel-template-modal", self.t("取消", "Cancel"))
                        .h(px(32.))
                        .px(px(14.))
                        .rounded(px(7.))
                        .bg(rgb(p.bg))
                        .border_color(rgb(p.line))
                        .on_click(cx.listener(|ui, _, _, cx| ui.request_close_template_editor(cx))),
                )
                .child(
                    p.primary("save-template")
                        .h(px(32.))
                        .px(px(16.))
                        .rounded(px(7.))
                        .child(submit_label)
                        .when(!saveable, |el| el.opacity(0.45))
                        .when(!can_click_save, |el| el.cursor_default())
                        .tooltip(p.tip(self.t("保存  Ctrl+S / Ctrl+Enter", "Save  Ctrl+S / Ctrl+Enter")))
                        .when(can_click_save, |el| {
                            el.on_click(cx.listener(|ui, _, _, cx| ui.save_template(cx)))
                        }),
                ),
        )
    }

    pub(crate) fn template_modal(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        if !self.in_templates() || !self.templates.editor_open {
            return None;
        }
        let editing = self.templates.id.is_some();
        let title = if editing {
            self.t("编辑命令模板", "Edit template")
        } else {
            self.t("新建命令模板", "New template")
        };
        let header = row()
            .flex_none()
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                text(title, 15., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(self.template_pin_toggle(p, cx))
            .child(
                subtle_icon_button("close-template-modal", CROSS, p.sub, 28., 15., p)
                    .tooltip(p.tip(self.t("关闭  Esc", "Close  Esc")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.request_close_template_editor(cx))),
            );
        let dialog = col()
            .relative()
            .occlude()
            .w(px(560.))
            .max_w(gpui::relative(0.92))
            .max_h(gpui::relative(0.86))
            .min_h_0()
            .rounded_xl()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .child(header)
            .child(self.template_form_body(false, p, cx))
            .child(scroll_hint(&self.templates.form_scroll, p))
            .child(self.template_form_footer(false, p, cx));
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .py(px(14.))
                .bg(rgba(if p.light_surface() {
                    0x0b13206b
                } else {
                    0x00000099
                }))
                .child(dialog),
        )
    }

    pub(super) fn quick_template_editor(&self, theme: Theme, cx: &Context<Self>) -> Div {
        let editing = self.templates.id.is_some();
        let title = if editing {
            self.t("编辑模板", "Edit template")
        } else {
            self.t("新建模板", "New template")
        };
        let p = Theme {
            panel: theme.menu_surface(),
            ..theme
        };
        let header = row()
            .flex_none()
            .h(px(40.))
            .px(px(14.))
            .gap(px(8.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                subtle_icon_button("quick-back", BACK, p.sub, 26., 15., p)
                    .tooltip(p.tip(self.t("返回列表  Esc", "Back to list  Esc")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.request_close_template_editor(cx))),
            )
            .child(
                text(title, 13.5, p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(self.template_pin_toggle(p, cx));
        col()
            .min_h_0()
            .child(header)
            .child(self.template_form_body(true, p, cx))
            .child(self.template_form_footer(true, p, cx))
    }
}
