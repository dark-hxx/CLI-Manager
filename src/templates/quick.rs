use super::form::{category_pill, scope_pill, subtle_icon_button};
use super::*;
use crate::settings::mix;
use gpui::{ClickEvent, MouseButton, Pixels, Size, anchored, deferred, point};

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct QuickTarget {
    project: Option<u64>,
    session: Option<(u64, uuid::Uuid)>,
}

fn submission(command: &str, mode: TermMode) -> Option<Vec<u8>> {
    let trimmed = command.trim_end_matches('\n');
    if !multiline_command(trimmed) || trimmed.trim().is_empty() {
        return None;
    }
    let mut bytes = keys::paste(trimmed, mode);
    bytes.extend(keys::encode(
        &Keystroke {
            key: "enter".into(),
            ..Default::default()
        },
        mode,
    )?);
    Some(bytes)
}

fn compact_command_preview(command: &str) -> String {
    if !command.contains('\n') {
        return command.to_owned();
    }
    command
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ↵ ")
}

impl Workspace {
    pub(crate) fn quick_target(&self) -> Option<QuickTarget> {
        self.menu.as_ref()?.quick
    }

    fn current_quick_target(&self) -> QuickTarget {
        let session = self.active().filter(|&id| self.visible(id)).and_then(|id| {
            let tab = self.tab(id)?;
            let session = tab.session()?;
            (!tab.parked && session.writable()).then_some((id, session.id))
        });
        QuickTarget {
            project: self.project_id(),
            session,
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
                        self.insert_quick(target_key, cx);
                    } else {
                        self.run_quick(target_key, cx);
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
                "没有可写的终端，无法执行或填入。",
                "No writable terminal is available to run or insert commands.",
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
            self.show(self.t("目标已变化，未执行", "Target changed. Not run."), cx);
            return;
        }
        let Some((tab, identity, command)) = self.expand_quick_command(key) else {
            cx.notify();
            return;
        };
        let sent = self.session(tab).is_some_and(|session| {
            session.id == identity
                && !session.done()
                && submission(&command, session.mode()).is_some_and(|bytes| session.input(bytes))
        });
        self.dismiss_quick(cx);
        if !sent {
            self.show(
                self.t("终端不可用，未执行", "Terminal unavailable. Not run."),
                cx,
            );
        }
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
        let mode = session.mode();
        // 没有括号粘贴时，终端会把多行文本的换行当作回车。
        if command.contains('\n') && !mode.contains(TermMode::BRACKETED_PASTE) {
            self.templates.error = Some(self.t(
                "当前终端不支持多行仅填入，请复制或直接执行。",
                "This terminal cannot insert multiple lines without submitting them. Copy or run the template instead.",
            ));
            cx.notify();
            return;
        }
        let sent = session.input(keys::paste(&command, mode));
        self.dismiss_quick(cx);
        if !sent {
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
        let target = self.quick_target();
        let ready = target
            .is_some_and(|value| value.session.is_some() && value == self.current_quick_target());
        let width = if self.templates.editor_open {
            448.
        } else {
            396.
        };
        let left = if self.prefs.workspace_layout.panel_left {
            46.
        } else {
            (f32::from(viewport.width) - width - 16.).max(8.)
        };

        let body = if self.templates.editor_open {
            self.quick_template_editor(base, cx)
        } else {
            let items = self.quick_items();
            let selected_key = self.selected_quick_key(&items);
            let header = row()
                .flex_none()
                .px(px(12.))
                .pt(px(11.))
                .pb(px(8.))
                .gap(px(8.))
                .child(
                    text(self.t("命令模板", "Command templates"), 13.5, theme.text)
                        .font_weight(FontWeight::SEMIBOLD),
                )
                .child(theme.badge(items.len().to_string()).rounded_full())
                .child(div().flex_1())
                .child(
                    row()
                        .id("quick-new")
                        .h(px(26.))
                        .px(px(8.))
                        .gap(px(4.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .border_1()
                        .border_color(rgb(theme.line))
                        .bg(rgb(theme.bg))
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.text))
                        .hover(move |s| s.bg(rgb(theme.hover)))
                        .child(icon(ADD, 13., theme.sub))
                        .child(self.t("新建", "New"))
                        .tooltip(theme.tip(self.t("新建模板  Ctrl+N", "New template  Ctrl+N")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_template_editor(None, cx))),
                )
                .child(
                    subtle_icon_button("quick-settings", GEAR, theme.muted, 26., 14., theme)
                        .tooltip(theme.tip(self.t("在设置中管理全部", "Manage all in Settings")))
                        .on_click(cx.listener(|ui, _, _, cx| ui.open_quick_settings(cx))),
                );

            let controls = col()
                .flex_none()
                .px(px(12.))
                .pb(px(8.))
                .gap(px(7.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .child(self.template_field_input(
                    Field::Search,
                    self.t("搜索名称、命令或分类…", "Search templates…"),
                    theme,
                    cx,
                ))
                .child(self.template_filters(theme, cx))
                .children(self.template_category_bar(true, theme, cx));

            let list = col()
                .id("quick-list")
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&self.templates.quick_scroll)
                .p(px(6.))
                .gap(px(2.))
                .when(items.is_empty(), |list| {
                    list.child(
                        col()
                            .py(px(24.))
                            .px(px(12.))
                            .items_center()
                            .gap(px(8.))
                            .child(text(
                                self.t("没有匹配的命令模板", "No matching templates"),
                                12.5,
                                theme.muted,
                            ))
                            .child(
                                theme
                                    .button("quick-empty-new", self.t("新建模板", "New template"))
                                    .h(px(28.))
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
                    let shown_command = compact_command_preview(&raw_command);
                    let lines = item.line_count();

                    row()
                        .id(("quick-row", index))
                        .group("quick-row")
                        .flex_none()
                        .gap(px(6.))
                        .px(px(8.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(rgb(if selected || deleting {
                            theme.hover
                        } else {
                            theme.panel
                        }))
                        .hover(move |style| style.bg(rgb(theme.hover)))
                        .child(
                            div()
                                .w(px(2.5))
                                .h(px(24.))
                                .flex_none()
                                .rounded_full()
                                .when(selected, |bar| bar.bg(rgb(theme.accent))),
                        )
                        .child(
                            col()
                                .id(("quick-open", index))
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.5))
                                .cursor_pointer()
                                .tooltip(theme.tip(raw_command))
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
                                        .when(item.pinned, |el| {
                                            el.child(icon(PIN, 11.5, theme.accent))
                                        })
                                        .child(
                                            text(&item.name, 13., theme.text)
                                                .min_w_0()
                                                .truncate()
                                                .font_weight(FontWeight::MEDIUM),
                                        )
                                        .child(scope_pill(key, item, scope, theme))
                                        .when(!item.category.is_empty(), |el| {
                                            el.child(category_pill(&item.category, theme))
                                        })
                                        .when(lines > 1, |el| {
                                            el.child(
                                                div()
                                                    .flex_none()
                                                    .px(px(4.))
                                                    .py(px(1.))
                                                    .rounded(px(4.))
                                                    .bg(rgb(mix(theme.panel, theme.text, 5)))
                                                    .text_size(px(10.))
                                                    .text_color(rgb(theme.muted))
                                                    .child(format!("{lines}L")),
                                            )
                                        }),
                                )
                                .child(
                                    text(
                                        if shown_command.is_empty() {
                                            self.t("尚未填写命令", "No command yet").to_owned()
                                        } else {
                                            shown_command
                                        },
                                        11.5,
                                        theme.muted,
                                    )
                                    .font_family(self.prefs.appearance.mono_font().to_owned())
                                    .truncate(),
                                ),
                        )
                        .when(!deleting, |entry| {
                            entry.child(
                                row()
                                    .flex_none()
                                    .gap(px(1.))
                                    .when(!selected, |el| {
                                        el.invisible().group_hover("quick-row", |s| s.visible())
                                    })
                                    .child(
                                        subtle_icon_button(
                                            ("quick-run", index),
                                            PLAY,
                                            theme.sub,
                                            24.,
                                            13.,
                                            theme,
                                        )
                                        .when(!can_run, |b| b.opacity(0.3).cursor_default())
                                        .when(
                                            can_run,
                                            |b| {
                                                b.tooltip(theme.tip(self.t(
                                                    "执行并发送回车  Enter",
                                                    "Run with Enter  Enter",
                                                )))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(move |ui, _, _, cx| {
                                                    ui.run_quick(key, cx)
                                                }))
                                            },
                                        ),
                                    )
                                    .child(
                                        subtle_icon_button(
                                            ("quick-insert", index),
                                            TERMINAL,
                                            theme.sub,
                                            24.,
                                            13.,
                                            theme,
                                        )
                                        .when(!can_run, |b| b.opacity(0.3).cursor_default())
                                        .when(
                                            can_run,
                                            |b| {
                                                b.tooltip(theme.tip(self.t(
                                                    "仅填入终端  Shift+Enter",
                                                    "Insert only  Shift+Enter",
                                                )))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(move |ui, _, _, cx| {
                                                    ui.insert_quick(key, cx)
                                                }))
                                            },
                                        ),
                                    )
                                    .child(
                                        subtle_icon_button(
                                            ("quick-copy", index),
                                            COPY,
                                            theme.sub,
                                            24.,
                                            13.,
                                            theme,
                                        )
                                        .when(!can_copy, |b| b.opacity(0.3).cursor_default())
                                        .when(
                                            can_copy,
                                            |b| {
                                                b.tooltip(theme.tip(
                                                    self.t("复制命令  Ctrl+C", "Copy  Ctrl+C"),
                                                ))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation()
                                                })
                                                .on_click(cx.listener(move |ui, _, _, cx| {
                                                    ui.copy_template_by_key(key, cx)
                                                }))
                                            },
                                        ),
                                    )
                                    .child(
                                        subtle_icon_button(
                                            ("quick-edit", index),
                                            PEN,
                                            theme.sub,
                                            24.,
                                            13.,
                                            theme,
                                        )
                                        .tooltip(theme.tip(self.t("编辑", "Edit")))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(
                                            cx.listener(move |ui, _, _, cx| {
                                                ui.open_template_editor(Some(key), cx)
                                            }),
                                        ),
                                    )
                                    .child(
                                        subtle_icon_button(
                                            ("quick-delete", index),
                                            TRASH,
                                            theme.sub,
                                            24.,
                                            13.,
                                            theme,
                                        )
                                        .tooltip(theme.tip(self.t("删除", "Delete")))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(
                                            cx.listener(move |ui, _, _, cx| {
                                                ui.preedit.clear();
                                                ui.templates.pending = Some(Pending::Delete(key));
                                                cx.notify();
                                            }),
                                        ),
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
                                        .px(px(8.))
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
                                        13.,
                                        theme,
                                    )
                                    .on_click(cx.listener(
                                        |ui, _, _, cx| {
                                            ui.templates.pending = None;
                                            cx.notify();
                                        },
                                    )),
                                )
                        })
                }));

            let footer = row()
                .flex_none()
                .px(px(12.))
                .py(px(7.))
                .border_t_1()
                .border_color(rgb(theme.line))
                .justify_between()
                .child(text(
                    self.t(
                        "↑↓ 选择 · Enter 执行 · Shift+Enter 仅填入",
                        "↑↓ Select · Enter Run · Shift+Enter Insert",
                    ),
                    11.,
                    theme.muted,
                ))
                .child(text(self.t("Esc 关闭", "Esc Close"), 11., theme.muted));

            col()
                .min_h_0()
                .child(header)
                .child(controls)
                .when(!ready, |panel| {
                    panel.child(
                        text(
                            self.t("当前没有可写的终端", "No writable terminal is available"),
                            11.5,
                            theme.muted,
                        )
                        .px(px(12.))
                        .py(px(6.))
                        .bg(rgb(mix(theme.panel, theme.text, 4)))
                        .border_b_1()
                        .border_color(rgb(theme.line)),
                    )
                })
                .when_some(self.templates.error, |panel, error| {
                    panel.child(
                        text(error, 11.5, theme.red)
                            .px(px(12.))
                            .py(px(6.))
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
            .max_h((viewport.height - px(88.)).min(px(540.)))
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
        submission("echo ok", TermMode::empty()).unwrap(),
        b"echo ok\r"
    );
    assert_eq!(
        submission("echo ok", TermMode::BRACKETED_PASTE).unwrap(),
        b"\x1b[200~echo ok\x1b[201~\r"
    );
    assert_eq!(
        submission("echo a\necho b\n", TermMode::BRACKETED_PASTE).unwrap(),
        b"\x1b[200~echo a\necho b\x1b[201~\r"
    );
    assert_eq!(
        submission("echo a\necho b", TermMode::empty()).unwrap(),
        b"echo a\recho b\r"
    );
    assert_eq!(
        submission("echo ok", TermMode::ALT_SCREEN).unwrap(),
        b"echo ok\r"
    );
    assert_eq!(
        submission(
            "/help",
            TermMode::ALT_SCREEN | TermMode::BRACKETED_PASTE | TermMode::REPORT_ALL_KEYS_AS_ESC,
        )
        .unwrap(),
        b"\x1b[200~/help\x1b[201~\x1b[13u"
    );
    for command in [" ", "echo first\rsecond", "\x1b", "a\u{2028}b"] {
        assert!(submission(command, TermMode::empty()).is_none());
    }
}
