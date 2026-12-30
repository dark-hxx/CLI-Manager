use super::form::{category_pill, scope_pill, subtle_icon_button};
use super::*;
use crate::settings::mix;
use gpui::{MouseButton, MouseDownEvent, Stateful};

fn preview_lines(command: &str) -> (Vec<String>, usize) {
    let lines: Vec<&str> = command.lines().collect();
    if lines.is_empty() {
        return (Vec::new(), 0);
    }
    let mut shown: Vec<String> = lines.iter().take(2).map(|s| (*s).to_owned()).collect();
    if lines.len() > 2
        && let Some(last) = shown.last_mut()
    {
        last.push_str("  …");
    }
    (shown, lines.len())
}

impl Workspace {
    pub(super) fn template_filters(&self, p: Theme, cx: &Context<Self>) -> Div {
        let filters = [
            (Filter::All, self.t("全部", "All")),
            (Filter::Global, self.t("全局", "Global")),
            (Filter::Project, self.t("项目", "Project")),
            (Filter::Session, self.t("会话", "Session")),
        ];
        p.segmented()
            .children(filters.into_iter().map(|(filter, label)| {
                let selected = self.templates.filter == filter;
                p.segment(("template-filter", filter as usize), label, selected)
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.preedit.clear();
                        ui.templates.filter = filter;
                        ui.templates.reset_results();
                        if ui.quick_target().is_some() {
                            ui.templates.focus(Some(Field::Search));
                        }
                        cx.notify();
                    }))
            }))
    }

    pub(super) fn template_category_bar(
        &self,
        visible_only: bool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let categories = self.template_categories(visible_only, true);
        if categories.is_empty() && self.templates.category_filter.is_none() {
            return None;
        }
        let current = self.templates.category_filter.as_deref();
        let chip = |id: (&'static str, usize),
                    label: String,
                    active: bool,
                    value: Option<String>| {
            row()
                .id(id)
                .h(px(24.))
                .px(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .border_1()
                .border_color(rgb(if active { p.accent } else { p.line }))
                .bg(rgb(if active { p.active } else { p.panel }))
                .text_size(px(11.5))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .text_color(rgb(if active { p.accent } else { p.sub }))
                .hover(move |s| {
                    if active {
                        s
                    } else {
                        s.border_color(rgb(p.muted)).text_color(rgb(p.text))
                    }
                })
                .child(label)
                .on_click(cx.listener(move |ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    ui.templates.category_filter = value.clone();
                    ui.templates.reset_results();
                    if ui.quick_target().is_some() {
                        ui.templates.focus(Some(Field::Search));
                    }
                    cx.notify();
                }))
        };
        Some(
            row()
                .flex_none()
                .gap(px(6.))
                .flex_wrap()
                .child(chip(
                    ("tpl-cat-filter", 0),
                    self.t("全部分类", "All categories").to_owned(),
                    current.is_none(),
                    None,
                ))
                .children(categories.into_iter().enumerate().map(|(index, cat)| {
                    let active = current.is_some_and(|c| c.to_lowercase() == cat.to_lowercase());
                    chip(
                        ("tpl-cat-filter", index + 1),
                        cat.clone(),
                        active,
                        Some(cat),
                    )
                })),
        )
    }

    fn template_row_card(
        &self,
        index: usize,
        key: Key,
        item: &Template,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let highlighted = self.templates.search_cursor == Some(key);
        let deleting =
            matches!(self.templates.pending, Some(Pending::Delete(target)) if target == key);
        let scope = self.template_label(key, item);
        let row_id = match key {
            Key::Saved(id) => ("template", id),
            Key::Session { id, .. } => ("session-template", id),
        };
        let border = if highlighted || deleting {
            p.accent
        } else {
            mix(p.panel, p.text, if p.light_surface() { 9 } else { 10 })
        };
        let (shown_cmd, line_count) = preview_lines(&item.command);
        let preview = item.preview(&self.prefs);
        let can_copy = !item.command.trim().is_empty() && preview.is_ok();
        let shell_tab = self
            .template_shell()
            .filter(|tab| {
                item.visible_to(Some(tab.project))
                    && match key {
                        Key::Session { tab: owner, .. } => owner == tab.id,
                        Key::Saved(_) => true,
                    }
            })
            .map(|tab| tab.id);
        let can_insert = can_copy
            && shell_tab.is_some()
            && item.expand(self.project(), self.lang()).is_ok();

        let cmd_tooltip = match &preview {
            Ok(expanded) if item.has_variables() => format!(
                "{}\n\n{}: {}",
                item.command,
                self.t("展开结果", "Expanded"),
                expanded
            ),
            _ => item.command.clone(),
        };

        let main = col()
            .id(("tpl-open", index))
            .flex_1()
            .min_w_0()
            .gap(px(6.))
            .cursor_pointer()
            .on_click(cx.listener(move |ui, _, _, cx| ui.open_template_editor(Some(key), cx)))
            .child(
                row()
                    .gap(px(7.))
                    .flex_wrap()
                    .when(item.pinned, |el| el.child(icon(PIN, 13., p.accent)))
                    .child(
                        text(&item.name, 13.5, p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .min_w_0()
                            .truncate(),
                    )
                    .child(scope_pill(key, item, &scope, p))
                    .when(!item.category.is_empty(), |el| {
                        el.child(category_pill(&item.category, p))
                    })
                    .when(line_count > 1, |el| {
                        el.child(
                            div()
                                .flex_none()
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(rgb(mix(p.panel, p.text, 5)))
                                .text_size(px(10.5))
                                .text_color(rgb(p.muted))
                                .child(if self.lang() == Language::Chinese {
                                    format!("{line_count} 行")
                                } else {
                                    format!("{line_count} lines")
                                }),
                        )
                    }),
            )
            .child(if item.command.is_empty() {
                text(
                    self.t(
                        "尚未填写命令，点击编辑补充",
                        "No command yet. Click to add.",
                    ),
                    12.,
                    p.muted,
                )
                .into_any_element()
            } else {
                div()
                    .id(("tpl-cmd-preview", index))
                    .w_full()
                    .min_w_0()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(rgb(mix(p.panel, p.text, if p.light_surface() { 3 } else { 5 })))
                    .border_1()
                    .border_color(rgb(mix(p.panel, p.text, 7)))
                    .tooltip(p.tip(cmd_tooltip))
                    .child(
                        col().min_w_0().gap(px(2.)).children(shown_cmd.into_iter().map(|line| {
                            text(line, 12., p.sub)
                                .min_w_0()
                                .font_family(self.prefs.appearance.mono_font().to_owned())
                                .line_height(px(17.))
                                .truncate()
                        })),
                    )
                    .into_any_element()
            })
            .when(!item.description.is_empty(), |el| {
                el.child(text(&item.description, 12., p.muted).truncate())
            });

        let actions = if deleting {
            row()
                .flex_none()
                .gap(px(6.))
                .child(
                    p.button(("tpl-del-cancel", index), self.t("取消", "Cancel"))
                        .h(px(28.))
                        .rounded(px(7.))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.templates.pending = None;
                            cx.notify();
                        })),
                )
                .child(
                    p.button(("tpl-del-confirm", index), self.t("确认删除", "Delete"))
                        .h(px(28.))
                        .rounded(px(7.))
                        .bg(rgb(mix(p.panel, p.red, 12)))
                        .border_color(rgb(mix(p.panel, p.red, 28)))
                        .text_color(rgb(p.red))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.templates.pending = None;
                            ui.delete_template_by_key(key, cx);
                        })),
                )
        } else {
            let insert_tip = if !can_copy {
                self.t("当前模板无法展开为命令", "Template cannot expand into a command")
            } else if shell_tab.is_none() {
                self.t(
                    "请在当前项目启动兼容的普通 Shell",
                    "Open a compatible local shell in this project first",
                )
            } else if item.expand(self.project(), self.lang()).is_err() {
                self.t(
                    "模板属于其他项目，可复制，不可直接填入当前项目",
                    "Belongs to another project; copy is available",
                )
            } else {
                self.t("填入目标 Shell（不回车）", "Insert into shell (without Enter)")
            };
            row()
                .flex_none()
                .gap(px(2.))
                .when(!highlighted, |el| {
                    el.invisible().group_hover("tpl-row", |s| s.visible())
                })
                .child(
                    subtle_icon_button(
                        ("tpl-pin", index),
                        PIN,
                        if item.pinned { p.accent } else { p.sub },
                        28.,
                        14.,
                        p,
                    )
                    .tooltip(p.tip(if item.pinned {
                        self.t("取消置顶", "Unpin")
                    } else {
                        self.t("置顶常用", "Pin")
                    }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_template_pin(key, cx))),
                )
                .child(
                    subtle_icon_button(("tpl-copy", index), COPY, p.sub, 28., 14., p)
                        .tooltip(p.tip(self.t("复制命令", "Copy command")))
                        .when(!can_copy, |el| el.opacity(0.35).cursor_default())
                        .when(can_copy, |el| {
                            el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.copy_template_by_key(key, cx)
                                }))
                        }),
                )
                .child(
                    subtle_icon_button(("tpl-insert", index), TERMINAL, p.sub, 28., 14., p)
                        .tooltip(p.tip(insert_tip))
                        .when(!can_insert, |el| el.opacity(0.35).cursor_default())
                        .when(can_insert, |el| {
                            el.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.insert_template_by_key(key, shell_tab, cx)
                                }))
                        }),
                )
                .child(
                    subtle_icon_button(("tpl-edit", index), PEN, p.sub, 28., 14., p)
                        .tooltip(p.tip(self.t("编辑模板", "Edit template")))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.open_template_editor(Some(key), cx)
                        })),
                )
                .child(
                    subtle_icon_button(("tpl-delete", index), TRASH, p.sub, 28., 14., p)
                        .tooltip(p.tip(self.t("删除模板", "Delete template")))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.preedit.clear();
                            ui.templates.pending = Some(Pending::Delete(key));
                            cx.notify();
                        })),
                )
        };

        row()
            .id(row_id)
            .group("tpl-row")
            .w_full()
            .items_start()
            .gap(px(12.))
            .px(px(14.))
            .py(px(11.))
            .rounded(px(10.))
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(border))
            .shadow(p.settings_card_shadow())
            .hover(move |s| s.bg(rgb(p.hover)))
            .child(main)
            .child(actions)
    }

    pub fn templates_page(&self, p: Theme, width: gpui::Pixels, cx: &Context<Self>) -> Div {
        let narrow = f32::from(width) <= 720.;
        let items = self.matching_templates();
        let filtered = self.templates.filter != Filter::All
            || self.templates.category_filter.is_some()
            || self.templates.pinned_only
            || !self.templates.value(Field::Search).trim().is_empty();
        let show_pin_filter = self.has_pinned_templates(false) || self.templates.pinned_only;
        let multiple_shells = self
            .here()
            .filter(|tab| self.compatible_shell(tab))
            .count()
            >= 2;
        let search = self
            .template_field_input(
                Field::Search,
                self.t(
                    "搜索名称、命令、分类或项目",
                    "Search name, command, category or project",
                ),
                p,
                cx,
            )
            .when(narrow, |el| el.w_full())
            .when(!narrow, |el| el.w(px(268.)));

        let toolbar = col()
            .flex_none()
            .px(self.settings_gutter())
            .pt(px(16.))
            .pb(px(12.))
            .child(
                col()
                    .w_full()
                    .max_w(px(1080.))
                    .gap(px(10.))
                    .child(
                        row()
                            .w_full()
                            .flex_wrap()
                            .gap(px(10.))
                            .child(search)
                            .child(self.template_filters(p, cx))
                            .when(show_pin_filter, |el| {
                                let on = self.templates.pinned_only;
                                el.child(
                                    row()
                                        .id("template-pin-filter")
                                        .h(px(30.))
                                        .px(px(9.))
                                        .gap(px(5.))
                                        .rounded(px(7.))
                                        .cursor_pointer()
                                        .border_1()
                                        .border_color(rgb(if on { p.accent } else { p.line }))
                                        .bg(rgb(if on { p.active } else { p.panel }))
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(if on { p.accent } else { p.sub }))
                                        .hover(move |s| {
                                            if on {
                                                s
                                            } else {
                                                s.border_color(rgb(p.muted))
                                            }
                                        })
                                        .child(icon(PIN, 13., if on { p.accent } else { p.muted }))
                                        .child(self.t("仅置顶", "Pinned"))
                                        .on_click(cx.listener(|ui, _, _, cx| {
                                            ui.templates.pinned_only = !ui.templates.pinned_only;
                                            ui.templates.reset_results();
                                            cx.notify();
                                        })),
                                )
                            })
                            .when(multiple_shells, |el| {
                                el.child(
                                    div()
                                        .w(px(184.))
                                        .flex_none()
                                        .child(self.template_picker(Picker::Shell, p, cx)),
                                )
                            })
                            .when(!narrow, |el| el.child(div().flex_1()))
                            .child(
                                p.primary("new-template")
                                    .h(px(32.))
                                    .px(px(13.))
                                    .gap(px(6.))
                                    .rounded(px(8.))
                                    .text_size(px(12.5))
                                    .child(icon(ADD, 14., p.on_primary))
                                    .child(self.t("新建模板", "New template"))
                                    .tooltip(p.tip(self.t("新建模板  Ctrl+N", "New template  Ctrl+N")))
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.open_template_editor(None, cx)
                                    })),
                            ),
                    )
                    .children(self.template_category_bar(false, p, cx)),
            );

        let empty_card = if filtered {
            col()
                .w_full()
                .py(px(40.))
                .px(px(20.))
                .items_center()
                .gap(px(10.))
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .child(icon(SEARCH, 22., p.muted))
                .child(text(
                    self.t("未找到匹配的命令模板", "No matching command templates"),
                    13.,
                    p.sub,
                ))
                .child(
                    p.button("reset-template-filters", self.t("清空筛选条件", "Clear filters"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(line) = ui.templates.line_mut(Field::Search) {
                                *line = Line::default();
                            }
                            ui.templates.filter = Filter::All;
                            ui.templates.category_filter = None;
                            ui.templates.pinned_only = false;
                            ui.templates.reset_results();
                            cx.notify();
                        })),
                )
        } else {
            col()
                .w_full()
                .py(px(44.))
                .px(px(20.))
                .items_center()
                .gap(px(10.))
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(rgb(p.line))
                .bg(rgb(p.panel))
                .child(p.symbol(symbols::TEMPLATE, 26.))
                .child(
                    text(self.t("还没有命令模板", "No command templates yet"), 14., p.text)
                        .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    text(
                        self.t(
                            "把常用的构建、测试或分析命令存成模板，支持多行命令和项目变量。",
                            "Save frequent build, test or analysis commands with multi-line and variable support.",
                        ),
                        12.,
                        p.muted,
                    )
                    .text_center(),
                )
                .child(
                    p.primary("empty-new-template")
                        .mt(px(4.))
                        .h(px(32.))
                        .px(px(14.))
                        .gap(px(6.))
                        .child(icon(ADD, 14., p.on_primary))
                        .child(self.t("新建模板", "New template"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_template_editor(None, cx))),
                )
        };

        let list = col()
            .id("template-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.templates.list_scroll)
            .px(self.settings_gutter())
            .pb(px(40.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|ui, _: &MouseDownEvent, window, cx| {
                    window.focus(&ui.focus, cx);
                    if ui.templates.focus == Some(Field::Search) {
                        ui.templates.focus(None);
                        cx.notify();
                    }
                }),
            )
            .child(
                col()
                    .w_full()
                    .max_w(px(1080.))
                    .gap(px(8.))
                    .when(items.is_empty(), |el| el.child(empty_card))
                    .children(
                        items
                            .into_iter()
                            .enumerate()
                            .map(|(index, (key, item))| self.template_row_card(index, key, item, p, cx)),
                    ),
            );

        col()
            .flex_1()
            .min_h_0()
            .child(self.settings_heading(
                self.t("命令模板", "Command templates"),
                self.t(
                    "管理全局、项目与当前会话的命令模板，支持多行命令与项目变量。",
                    "Manage global, project and current session templates with multi-line commands and variables.",
                ),
                p,
                cx,
            ))
            .child(toolbar)
            .child(
                col()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(scroll_hint(&self.templates.list_scroll, p)),
            )
    }
}
