use super::form::{
    action_icon_button, category_pill, direct_send_button, scope_pill, star_amber,
    subtle_icon_button, tag_pill, use_count_pill,
};
use super::view::preview_lines;
use super::*;
use crate::settings::mix;
use gpui::{ClickEvent, MouseButton, Pixels, Size, anchored, deferred, point};

const TERMINAL_SUBMIT_DELAY: std::time::Duration = std::time::Duration::from_millis(180);
const SHELL_SUBMIT_DELAY: std::time::Duration = std::time::Duration::from_millis(60);

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct QuickTarget {
    project: Option<u64>,
    session: Option<(u64, uuid::Uuid)>,
    chat: bool,
}

fn submission_body(command: &str, mode: TermMode) -> Option<Vec<u8>> {
    let trimmed = command.trim_end_matches('\n');
    if !multiline_command(trimmed) || trimmed.trim().is_empty() {
        return None;
    }
    Some(keys::paste(trimmed, mode))
}

fn submission_enter(mode: TermMode) -> Vec<u8> {
    keys::encode(
        &Keystroke {
            key: "enter".into(),
            ..Default::default()
        },
        mode,
    )
    .unwrap_or_else(|| b"\r".to_vec())
}

fn submit_delay(tool: Tool, mode: TermMode) -> std::time::Duration {
    if !tool.is_shell() || mode.contains(TermMode::BRACKETED_PASTE) {
        TERMINAL_SUBMIT_DELAY
    } else {
        SHELL_SUBMIT_DELAY
    }
}

impl Workspace {
    pub(crate) fn quick_target(&self) -> Option<QuickTarget> {
        self.menu.as_ref()?.quick
    }

    fn current_quick_target(&self) -> QuickTarget {
        let mut chat = false;
        let session = self.active().filter(|&id| self.visible(id)).and_then(|id| {
            let tab = self.tab(id)?;
            let session = tab.session()?;
            let in_chat = self.chat_shown(id);
            let alive = !in_chat || self.chat_alive(id);
            chat = in_chat;
            (!tab.parked && session.writable() && alive).then_some((id, session.id))
        });
        QuickTarget {
            project: self.project_id(),
            session,
            chat: session.is_some() && chat,
        }
    }

    pub(super) fn quick_items(&self) -> Vec<(Key, &Template)> {
        self.matching_templates()
            .into_iter()
            .filter(|(_, item)| item.visible_to(self.project_id()))
            .collect()
    }

    pub(crate) fn open_quick_templates(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::Settings || self.confirm.is_some() || self.editor.is_some() {
            return;
        }
        let target = self.current_quick_target();
        self.popup(0, Default::default(), cx);
        if let Some(menu) = &mut self.menu {
            menu.quick = Some(target);
        }
        self.templates.clear_form(&self.prefs);
        self.templates.focus(Some(Field::Search));
        self.templates.quick_cursor = self.quick_items().first().map(|(key, _)| *key);
    }

    fn dismiss_quick(&mut self, cx: &mut Context<Self>) {
        self.menu = None;
        self.preedit.clear();
        self.templates.blur();
        cx.notify();
    }

    fn open_quick_settings(&mut self, cx: &mut Context<Self>) {
        self.navigate(Page::Settings, cx);
        self.section = Section::Templates;
        self.templates.clear_form(&self.prefs);
        cx.notify();
    }

    fn selected_quick_key(&self, items: &[(Key, &Template)]) -> Option<Key> {
        self.templates
            .quick_cursor
            .filter(|key| items.iter().any(|(id, _)| id == key))
            .or_else(|| items.first().map(|(id, _)| *id))
    }

    pub(crate) fn quick_template_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.templates.editor_open {
            return self.template_editor_key(key, cx);
        }
        let ctrl = key.modifiers.control && !key.modifiers.shift && !key.modifiers.alt;
        let name = key.key.as_str();
        let items: Vec<Key> = self.quick_items().into_iter().map(|(id, _)| id).collect();
        let current_idx = self
            .templates
            .quick_cursor
            .and_then(|cursor| items.iter().position(|id| *id == cursor));
        let selected_key = self
            .templates
            .quick_cursor
            .filter(|cursor| items.contains(cursor))
            .or_else(|| items.first().copied());

        match name {
            "escape" => {
                if self.templates.pending.is_some() {
                    self.templates.pending = None;
                } else {
                    self.dismiss_quick(cx);
                    return true;
                }
            }
            _ if self.templates.pending.is_some() => return true,
            "n" if ctrl => self.open_template_editor(None, cx),
            "tab" => {
                self.templates.filter = self.templates.filter.next();
                self.templates.reset_results();
                self.templates.error = None;
                self.templates.quick_cursor = self.quick_items().first().map(|(id, _)| *id);
            }
            "up" | "down" => {
                self.templates.error = None;
                if !items.is_empty() {
                    let next = match (current_idx, name) {
                        (None, "up") => items.len() - 1,
                        (None, _) => 0,
                        (Some(idx), "up") => (idx + items.len() - 1) % items.len(),
                        (Some(idx), _) => (idx + 1) % items.len(),
                    };
                    self.templates.quick_cursor = Some(items[next]);
                    self.templates.quick_scroll.scroll_to_item(next);
                }
            }
            "enter" => {
                if let Some(target_key) = selected_key {
                    if key.modifiers.shift {
                        self.run_quick(target_key, cx);
                    } else {
                        self.insert_quick(target_key, cx);
                    }
                    return true;
                }
                return true;
            }
            _ => {
                let Some(line) = self.templates.line_mut(Field::Search) else {
                    return false;
                };
                match name {
                    "a" if ctrl => line.select_all(),
                    "c" if ctrl => {
                        if line.selected() {
                            cx.write_to_clipboard(ClipboardItem::new_string(
                                line.selected_text().to_owned(),
                            ));
                        } else if let Some(target_key) = selected_key {
                            self.copy_template_by_key(target_key, cx);
                        } else {
                            return false;
                        }
                    }
                    "v" if ctrl => {
                        if let Some(value) = cx.read_from_clipboard().and_then(|item| item.text()) {
                            self.template_insert(&value);
                            self.templates.quick_cursor =
                                self.quick_items().first().map(|(id, _)| *id);
                        }
                    }
                    name @ ("backspace" | "delete" | "left" | "right" | "home" | "end") => {
                        line.edit(name);
                        if matches!(name, "backspace" | "delete") {
                            self.templates.reset_results();
                            self.templates.quick_cursor =
                                self.quick_items().first().map(|(id, _)| *id);
                        }
                        self.templates.error = None;
                    }
                    _ => return key.modifiers.control || key.modifiers.alt,
                }
            }
        }
        cx.notify();
        true
    }

    fn expand_quick_command(&mut self, key: Key) -> Option<(u64, uuid::Uuid, String)> {
        let target = self.quick_target()?;
        if target != self.current_quick_target() || !self.preedit.is_empty() {
            return None;
        }
        let Some((tab, identity)) = target.session else {
            self.templates.error = Some(self.t(
                "没有可写的终端或对话，无法填入或发送。",
                "No writable terminal or conversation is available to insert or send.",
            ));
            return None;
        };
        let (_, item) = self.quick_items().into_iter().find(|(id, _)| *id == key)?;
        match item.expand(self.project(), self.lang()) {
            Ok(command) => Some((tab, identity, command)),
            Err(reason) => {
                self.templates.error = Some(reason);
                None
            }
        }
    }

    fn run_quick(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(target) = self.quick_target() else {
            return;
        };
        if target != self.current_quick_target() || !self.preedit.is_empty() {
            self.dismiss_quick(cx);
            self.show(self.t("目标已变化，未发送", "Target changed. Not sent."), cx);
            return;
        }
        let Some((tab, identity, command)) = self.expand_quick_command(key) else {
            cx.notify();
            return;
        };
        if self.chat_shown(tab) {
            if !self
                .session(tab)
                .is_some_and(|session| session.id == identity && !session.done())
            {
                self.dismiss_quick(cx);
                self.show(self.t("对话已结束，未发送", "Session unavailable. Not sent."), cx);
                return;
            }
            let sent = self.chat_send_template(tab, command, cx);
            if sent {
                self.record_template_use(key);
            }
            self.dismiss_quick(cx);
            return;
        }
        let Some((body, delay)) = self.tab(tab).and_then(|t| {
            let session = t.session().filter(|s| s.id == identity && s.writable())?;
            let mode = session.mode();
            let body = submission_body(&command, mode)?;
            Some((body, submit_delay(t.tool, mode)))
        }) else {
            self.dismiss_quick(cx);
            self.show(
                self.t("终端不可用，未执行", "Terminal unavailable. Not run."),
                cx,
            );
            return;
        };
        let sent = self
            .session(tab)
            .is_some_and(|session| session.id == identity && session.input(body));
        if sent {
            self.record_template_use(key);
            self.dismiss_quick(cx);
            self.focus_tab(tab, cx);
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |ui, cx| {
                    if let Some(session) =
                        ui.session(tab).filter(|s| s.id == identity && s.writable())
                    {
                        session.input(submission_enter(session.mode()));
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }
        self.dismiss_quick(cx);
        self.show(
            self.t("终端不可用，未执行", "Terminal unavailable. Not run."),
            cx,
        );
    }

    fn insert_quick(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(target) = self.quick_target() else {
            return;
        };
        if target != self.current_quick_target() || !self.preedit.is_empty() {
            self.dismiss_quick(cx);
            self.show(
                self.t("目标已变化，未填入", "Target changed. Not inserted."),
                cx,
            );
            return;
        }
        let Some((tab, identity, command)) = self.expand_quick_command(key) else {
            cx.notify();
            return;
        };
        let Some(session) = self
            .session(tab)
            .filter(|s| s.id == identity && s.writable())
        else {
            self.dismiss_quick(cx);
            self.show(
                self.t(
                    "终端不可用，未填入",
                    "Terminal unavailable. Nothing inserted.",
                ),
                cx,
            );
            return;
        };
        if self.chat_shown(tab) {
            if self.chat_insert_template(tab, &command, cx) {
                self.record_template_use(key);
            }
            self.dismiss_quick(cx);
            return;
        }
        let mode = session.mode();
        // 没有括号粘贴时，终端会把多行文本的换行当作回车。
        if command.contains('\n') && !mode.contains(TermMode::BRACKETED_PASTE) {
            self.templates.error = Some(self.t(
                "当前终端不支持多行仅填入，请复制或点击直发。",
                "This terminal cannot insert multiple lines without submitting. Copy or send it instead.",
            ));
            cx.notify();
            return;
        }
        let sent = session.input(keys::paste(&command, mode));
        if sent {
            self.record_template_use(key);
            self.dismiss_quick(cx);
        } else {
            self.dismiss_quick(cx);
            self.show(
                self.t(
                    "终端不可用，未填入",
                    "Terminal unavailable. Nothing inserted.",
                ),
                cx,
            );
        }
    }

    pub(crate) fn quick_templates(
        &self,
        viewport: Size<Pixels>,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let base = self.side_theme();
        let theme = Theme {
            panel: base.menu_surface(),
            ..base
        };
        let amber = star_amber(theme);
        let target = self.quick_target();
        let ready = target
            .is_some_and(|value| value.session.is_some() && value == self.current_quick_target());
        let vw = f32::from(viewport.width);
        let width = 416.0_f32.min((vw - 40.).max(320.));
        let show_hint = width >= 380.;
        let left = if self.prefs.workspace_layout.panel_left {
            46.
        } else {
            (vw - width - 16.).max(8.)
        };

        let body = if self.templates.editor_open {
            self.quick_template_editor(base, cx)
        } else {
            let items = self.quick_items();
            let selected_key = self.selected_quick_key(&items);
            let new_btn = row()
                .id("quick-new")
                .h(px(24.))
                .px(px(8.))
                .gap(px(4.))
                .rounded(px(6.))
                .cursor_pointer()
                .border_1()
                .border_color(rgb(mix(theme.panel, theme.green, 42)))
                .bg(rgb(mix(
                    theme.panel,
                    theme.green,
                    if theme.light_surface() { 12 } else { 16 },
                )))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.green))
                .hover(move |s| {
                    s.bg(rgb(mix(
                        theme.panel,
                        theme.green,
                        if theme.light_surface() { 20 } else { 24 },
                    )))
                    .border_color(rgb(theme.green))
                })
                .child(icon(ADD, 12., theme.green))
                .child(self.t("新建", "New"))
                .tooltip(theme.tip(self.t("新建模板  Ctrl+N", "New template  Ctrl+N")))
                .on_click(cx.listener(|ui, _, _, cx| ui.open_template_editor(None, cx)));

            let header = row()
                .flex_none()
                .px(px(12.))
                .pt(px(10.))
                .pb(px(8.))
                .gap(px(6.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(theme.symbol(symbols::TEMPLATE, 15.))
                .child(
                    text(self.t("命令模板", "Command templates"), 13., theme.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .when(show_hint, |el| {
                    el.child(
                        text(
                            self.t("单击填入 / ⚡直发", "Click to insert / Send"),
                            11.,
                            theme.muted,
                        )
                        .min_w_0()
                        .truncate(),
                    )
                })
                .child(div().flex_1())
                .child(new_btn)
                .child(
                    subtle_icon_button("quick-settings", GEAR, theme.muted, 24., 13.5, theme)
                        .tooltip(theme.tip(self.t("在设置中管理全部", "Manage all in Settings")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_quick_settings(cx))),
                )
                .child(
                    subtle_icon_button("quick-close", CROSS, theme.muted, 24., 13.5, theme)
                        .tooltip(theme.tip(self.t("关闭  Esc", "Close  Esc")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.dismiss_quick(cx))),
                );

            let controls = col()
                .flex_none()
                .px(px(12.))
                .py(px(8.))
                .gap(px(7.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(self.template_field_input(
                    Field::Search,
                    self.t(
                        "搜索标题、正文、分类或标签…",
                        "Search title, content, category or tags…",
                    ),
                    theme,
                    cx,
                ))
                .child(
                    row()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(self.template_category_bar(true, theme, cx))
                        .child(self.template_filters(theme, cx)),
                );

            let has_filter = !self.templates.value(Field::Search).trim().is_empty()
                || self.templates.category_tab != CategoryTab::All
                || self.templates.filter != Filter::All;

            let list = col()
                .id("quick-list")
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.templates.quick_scroll)
                .p(px(8.))
                .gap(px(5.))
                .when(items.is_empty(), |list| {
                    list.child(
                        col()
                            .py(px(22.))
                            .px(px(12.))
                            .items_center()
                            .gap(px(8.))
                            .child(text(
                                if has_filter {
                                    self.t(
                                        "未匹配到命令模板，可调整筛选或点击「+ 新建」",
                                        "No matching templates. Adjust filters or create one.",
                                    )
                                } else {
                                    self.t(
                                        "还没有命令模板，点击右上角「+ 新建」快速沉淀",
                                        "No command templates yet. Click + New to create one.",
                                    )
                                },
                                12.,
                                theme.muted,
                            ))
                            .child(
                                theme
                                    .button("quick-empty-new", self.t("新建模板", "New template"))
                                    .h(px(26.))
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.open_template_editor(None, cx)
                                    })),
                            ),
                    )
                })
                .children(items.into_iter().enumerate().map(|(index, (key, item))| {
                    let deleting = matches!(
                        self.templates.pending,
                        Some(Pending::Delete(selected)) if selected == key
                    );
                    let selected = selected_key == Some(key);
                    let scope = match key {
                        Key::Session { .. } => self.t("会话", "Session"),
                        _ if item.project.is_some() => self.t("项目", "Project"),
                        _ => self.t("全局", "Global"),
                    };
                    let expanded = item.expand(self.project(), self.lang());
                    let can_copy = expanded.is_ok();
                    let can_run = ready && can_copy;
                    let raw_command = expanded.unwrap_or_else(|_| item.command.clone());
                    let (shown_lines, line_count) = preview_lines(&raw_command);
                    let card_tooltip = if item.description.is_empty() {
                        raw_command.clone()
                    } else {
                        format!("{raw_command}\n\n{}", item.description)
                    };
                    let border = if selected || deleting {
                        theme.blue
                    } else {
                        mix(theme.panel, theme.text, 10)
                    };
                    let bg = if selected || deleting {
                        mix(
                            theme.panel,
                            theme.blue,
                            if theme.light_surface() { 7 } else { 10 },
                        )
                    } else {
                        mix(theme.panel, theme.text, 2)
                    };
                    let hover_border = mix(theme.panel, theme.blue, 55);

                    row()
                        .id(("quick-row", index))
                        .group("quick-row")
                        .flex_none()
                        .items_start()
                        .gap(px(7.))
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(border))
                        .bg(rgb(bg))
                        .hover(move |style| {
                            style
                                .bg(rgb(theme.hover))
                                .border_color(rgb(hover_border))
                        })
                        .child(
                            col()
                                .id(("quick-open", index))
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .cursor_pointer()
                                .tooltip(theme.tip(card_tooltip))
                                .on_click(cx.listener(move |ui, event: &ClickEvent, _, cx| {
                                    ui.templates.quick_cursor = Some(key);
                                    if event.modifiers().shift || event.click_count() >= 2 {
                                        ui.run_quick(key, cx);
                                        return;
                                    }
                                    let Some(target) = ui.quick_target() else {
                                        ui.insert_quick(key, cx);
                                        return;
                                    };
                                    cx.spawn(async move |this, cx| {
                                        cx.background_executor()
                                            .timer(std::time::Duration::from_millis(500))
                                            .await;
                                        let _ = this.update(cx, |ui, cx| {
                                            if ui.quick_target() == Some(target)
                                                && ui.templates.quick_cursor == Some(key)
                                            {
                                                ui.insert_quick(key, cx);
                                            }
                                        });
                                    })
                                    .detach();
                                }))
                                .child(
                                    row()
                                        .gap(px(5.))
                                        .flex_wrap()
                                        .when(item.pinned, |el| {
                                            el.child(icon("StarFilled", 11.5, amber))
                                        })
                                        .child(
                                            text(&item.name, 13., theme.text)
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD),
                                        )
                                        .when(!item.category.is_empty(), |el| {
                                            el.child(category_pill(&item.category, theme))
                                        })
                                        .when(item.use_count > 0, |el| {
                                            el.child(use_count_pill(
                                                item.use_count,
                                                self.lang(),
                                                theme,
                                            ))
                                        })
                                        .when(
                                            item.project.is_some()
                                                || matches!(key, Key::Session { .. }),
                                            |el| el.child(scope_pill(key, item, scope, theme)),
                                        )
                                        .children(
                                            item.tags
                                                .iter()
                                                .take(3)
                                                .map(|tag| tag_pill(tag, theme)),
                                        )
                                        .when(line_count > 1, |el| {
                                            el.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(5.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgb(mix(theme.panel, theme.text, 5)))
                                                    .text_size(px(10.))
                                                    .text_color(rgb(theme.muted))
                                                    .child(if self.lang() == Language::Chinese {
                                                        format!("{line_count} 行")
                                                    } else {
                                                        format!("{line_count}L")
                                                    }),
                                            )
                                        }),
                                )
                                .child(if shown_lines.is_empty() {
                                    text(
                                        self.t("尚未填写命令", "No command yet"),
                                        11.5,
                                        theme.muted,
                                    )
                                    .into_any_element()
                                } else {
                                    text(shown_lines.join("\n"), 11.5, theme.sub)
                                        .min_w_0()
                                        .line_height(px(16.))
                                        .whitespace_normal()
                                        .line_clamp(2)
                                        .into_any_element()
                                }),
                        )
                        .when(!deleting, |entry| {
                            entry.child(
                                row()
                                    .flex_none()
                                    .gap(px(3.))
                                    .items_center()
                                    .child(
                                        direct_send_button(
                                            ("quick-run", index),
                                            self.t("直发", "Send"),
                                            can_run,
                                            theme,
                                        )
                                        .when(can_run, |b| {
                                            b.tooltip(theme.tip(self.t(
                                                "立即发送（Shift+Enter / Shift+单击）",
                                                "Send immediately (Shift+Enter / Shift+Click)",
                                            )))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation()
                                            })
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                ui.run_quick(key, cx)
                                            }))
                                        }),
                                    )
                                    .child(
                                        action_icon_button(
                                            ("quick-pin", index),
                                            if item.pinned { "StarFilled" } else { "Star" },
                                            mix(theme.sub, amber, 55),
                                            item.pinned,
                                            amber,
                                            false,
                                            24.,
                                            12.5,
                                            theme,
                                        )
                                        .tooltip(theme.tip(if item.pinned {
                                            self.t("取消置顶", "Unpin")
                                        } else {
                                            self.t("收藏常用", "Star")
                                        }))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.toggle_template_pin(key, cx)
                                        })),
                                    )
                                    .child(
                                        action_icon_button(
                                            ("quick-edit", index),
                                            PEN,
                                            theme.sub,
                                            false,
                                            theme.accent,
                                            false,
                                            24.,
                                            12.5,
                                            theme,
                                        )
                                        .tooltip(theme.tip(self.t("编辑", "Edit")))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.open_template_editor(Some(key), cx)
                                        })),
                                    )
                                    .child(
                                        action_icon_button(
                                            ("quick-delete", index),
                                            TRASH,
                                            theme.sub,
                                            false,
                                            theme.red,
                                            true,
                                            24.,
                                            12.5,
                                            theme,
                                        )
                                        .tooltip(theme.tip(self.t("删除", "Delete")))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.preedit.clear();
                                            ui.templates.pending = Some(Pending::Delete(key));
                                            cx.notify();
                                        })),
                                    ),
                            )
                        })
                        .when(deleting, |entry| {
                            entry
                                .child(
                                    theme
                                        .button(
                                            ("quick-confirm", index),
                                            self.t("确认删除", "Delete?"),
                                        )
                                        .h(px(24.))
                                        .px(px(7.))
                                        .rounded(px(6.))
                                        .bg(rgb(mix(theme.panel, theme.red, 12)))
                                        .text_color(rgb(theme.red))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.templates.pending = None;
                                            ui.delete_template_by_key(key, cx);
                                        })),
                                )
                                .child(
                                    subtle_icon_button(
                                        ("quick-cancel", index),
                                        CROSS,
                                        theme.sub,
                                        24.,
                                        12.5,
                                        theme,
                                    )
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.templates.pending = None;
                                        cx.notify();
                                    })),
                                )
                        })
                }));

            let footer = row()
                .flex_none()
                .px(px(12.))
                .py(px(6.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .justify_between()
                .gap(px(8.))
                .child(
                    text(
                        self.t(
                            "单击/Enter 填入 · ⚡/Shift+Enter 发送",
                            "Click/Enter Insert · ⚡/Shift+Enter Send",
                        ),
                        10.5,
                        theme.muted,
                    )
                    .min_w_0()
                    .truncate(),
                )
                .child(text(
                    self.t("Tab 作用域 · Esc 关闭", "Tab Scope · Esc Close"),
                    10.5,
                    theme.muted,
                ));

            col()
                .min_h_0()
                .child(header)
                .child(controls)
                .when(!ready, |panel| {
                    panel.child(
                        text(
                            self.t(
                                "当前没有可写的终端或对话",
                                "No writable terminal or conversation is available",
                            ),
                            11.,
                            theme.muted,
                        )
                        .px(px(12.))
                        .py(px(5.))
                        .bg(rgb(mix(theme.panel, theme.text, 4)))
                        .border_b_1()
                        .border_color(rgb(theme.line)),
                    )
                })
                .when_some(self.templates.error, |panel, error| {
                    panel.child(
                        text(error, 11., theme.red)
                            .px(px(12.))
                            .py(px(5.))
                            .bg(rgb(mix(theme.panel, theme.red, 9)))
                            .border_b_1()
                            .border_color(rgb(theme.line)),
                    )
                })
                .child(
                    col()
                        .relative()
                        .min_h_0()
                        .child(list)
                        .child(scroll_hint(&self.templates.quick_scroll, theme)),
                )
                .child(footer)
        };

        let panel = base
            .floating_menu("quick-templates")
            .p(px(0.))
            .w(px(width))
            .max_h((viewport.height - px(120.)).min(px(430.)))
            .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                if ui.templates.picker.is_some() {
                    return;
                }
                if ui.templates.editor_open && ui.templates.dirty(&ui.prefs) {
                    ui.templates.pending = Some(Pending::Discard(None));
                    cx.notify();
                    return;
                }
                ui.dismiss_quick(cx);
            }))
            .child(body);

        deferred(
            anchored()
                .position(point(px(left), px(72.)))
                .snap_to_window_with_margin(px(8.))
                .child(panel),
        )
        .with_priority(2)
    }
}

#[test]
fn quick_execution_terminates_valid_single_and_multiline_commands() {
    assert_eq!(
        submission_body("echo ok", TermMode::empty()).unwrap(),
        b"echo ok"
    );
    assert_eq!(
        submission_body("echo ok", TermMode::BRACKETED_PASTE).unwrap(),
        b"\x1b[200~echo ok\x1b[201~"
    );
    assert_eq!(
        submission_body("echo a\necho b\n", TermMode::BRACKETED_PASTE).unwrap(),
        b"\x1b[200~echo a\necho b\x1b[201~"
    );
    assert_eq!(
        submission_body("echo a\necho b", TermMode::empty()).unwrap(),
        b"echo a\recho b"
    );
    assert_eq!(
        submission_body("echo ok", TermMode::ALT_SCREEN).unwrap(),
        b"echo ok"
    );
    assert_eq!(submission_enter(TermMode::empty()), b"\r");
    assert_eq!(submission_enter(TermMode::ALT_SCREEN), b"\r");
    assert_eq!(
        submission_enter(
            TermMode::ALT_SCREEN | TermMode::BRACKETED_PASTE | TermMode::REPORT_ALL_KEYS_AS_ESC,
        ),
        b"\x1b[13u"
    );
    assert_eq!(
        submit_delay(Tool::PowerShell, TermMode::empty()),
        SHELL_SUBMIT_DELAY
    );
    assert_eq!(
        submit_delay(Tool::PowerShell, TermMode::BRACKETED_PASTE),
        TERMINAL_SUBMIT_DELAY
    );
    assert_eq!(
        submit_delay(Tool::Codex, TermMode::empty()),
        TERMINAL_SUBMIT_DELAY
    );
    for command in [" ", "echo first\rsecond", "\x1b", "a\u{2028}b"] {
        assert!(submission_body(command, TermMode::empty()).is_none());
    }
}
