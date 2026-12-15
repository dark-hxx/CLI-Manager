use super::*;

const TEMPLATE_ICON: &str =
    "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2 M6 9l3 3-3 3 M12 15h5";

impl Workspace {
    fn template_input(
        &self,
        field: Field,
        hint: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let line = &self.templates.lines[field as usize];
        let active = self.templates.focus == Some(field);
        let search = field == Field::Search;
        let blank = line.query.is_empty();
        let area = row()
            .id(("template-field", field as usize))
            .flex_1()
            .min_w_0()
            .h(px(32.))
            .cursor_text()
            .when(search && !active, |el| {
                el.tooltip(p.tip(self.t(
                    "Ctrl+F 搜索，↑ ↓ 选择，Enter 编辑",
                    "Ctrl+F to search, ↑ ↓ to select, Enter to edit",
                )))
            })
            .when(field == Field::Command && !blank, |el| {
                el.font_family(self.prefs.appearance.mono_font().to_owned())
            })
            .when(active, |el| {
                el.child(self.line_field(line, hint, p, cx).h(px(32.)).bg(rgb(p.bg)))
            })
            .when(!active, |el| {
                el.gap(px(6.))
                    .px(px(9.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(p.line))
                    .bg(rgb(p.bg))
                    .hover(move |s| s.border_color(rgb(p.muted)))
                    .when(search, |el| el.child(icon(SEARCH, 14., p.muted)))
                    .child(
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _, window, cx| {
                    window.focus(&ui.focus, cx);
                    if ui.templates.focus != Some(field) {
                        ui.preedit.clear();
                    }
                    ui.templates.focus(Some(field));
                    cx.notify();
                }),
            );
        row()
            .flex_none()
            .min_w_0()
            .child(area)
            .when(search && !blank, |el| {
                el.child(
                    p.icon_button("clear-template-query", CROSS)
                        .tooltip(p.tip(self.t("清空搜索", "Clear search")))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.templates.lines[Field::Search as usize] = Line::default();
                            ui.templates.reset_results();
                            ui.templates.focus(Some(Field::Search));
                            ui.preedit.clear();
                            cx.notify();
                        })),
                )
            })
    }

    fn template_filters(&self, p: Theme, cx: &Context<Self>) -> Div {
        let filters = [
            (Filter::All, self.t("全部", "All")),
            (Filter::Global, self.t("全局", "Global")),
            (Filter::Project, self.t("项目", "Project")),
            (Filter::Session, self.t("会话", "Session")),
        ];
        row()
            .flex_none()
            .h(px(32.))
            .p(px(3.))
            .gap(px(2.))
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .rounded_lg()
            .children(filters.into_iter().map(|(filter, label)| {
                let selected = self.templates.filter == filter;
                row()
                    .id(("template-filter", filter as usize))
                    .h_full()
                    .px(px(9.))
                    .rounded_md()
                    .cursor_pointer()
                    .when(selected, |el| el.bg(rgb(p.panel)).shadow_sm())
                    .when(!selected, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                    .child(text(label, 12., if selected { p.accent } else { p.sub }))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        window.focus(&ui.focus, cx);
                        ui.preedit.clear();
                        ui.templates.focus(Some(Field::Search));
                        ui.templates.filter = filter;
                        ui.templates.reset_results();
                        cx.notify();
                    }))
            }))
    }

    fn template_list(&self, narrow: bool, p: Theme, cx: &Context<Self>) -> Div {
        let items = self.matching_templates();
        let filtered = self.templates.filter != Filter::All
            || !self.templates.value(Field::Search).trim().is_empty();
        let header = row()
            .gap(px(5.))
            .flex_none()
            .px(px(13.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.rail))
            .child(
                text(self.t("模板列表", "Templates"), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .min_w_0()
                    .truncate(),
            )
            .child(p.badge(items.len().to_string()).rounded_full())
            .child(div().flex_1())
            .child(
                p.primary("new-template")
                    .h(px(32.))
                    .px(px(11.))
                    .gap(px(6.))
                    .text_size(px(13.))
                    .child(icon(ADD, 14., p.on_primary))
                    .child(self.t("新建模板", "New"))
                    .tooltip(p.tip(self.t("新建模板  Ctrl+N", "New template  Ctrl+N")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.select_template(None, cx))),
            );
        let list = col()
            .id("template-list")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.templates.list_scroll)
            .p(px(10.))
            .gap(px(5.))
            .when(items.is_empty(), |el| {
                el.child(
                    row()
                        .flex_none()
                        .min_h(px(55.))
                        .px(px(6.))
                        .rounded_lg()
                        .justify_center()
                        .border_1()
                        .border_dashed()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.rail))
                        .child(text(
                            if filtered {
                                self.t("未找到匹配的模板", "No matching templates")
                            } else {
                                self.t("暂无模板，请点击新建。", "Choose New to create a template.")
                            },
                            12.,
                            p.sub,
                        )),
                )
            })
            .children(items.into_iter().map(|(key, item)| {
                let selected = self.templates.id == Some(key);
                let highlighted = self.templates.search_cursor == Some(key);
                let scope = self.template_label(key, item);
                let row_id = match key {
                    Key::Saved(id) => ("template", id),
                    Key::Session { id, .. } => ("session-template", id),
                };
                let subtitle: &str = if !item.command.is_empty() {
                    &item.command
                } else if !item.description.is_empty() {
                    &item.description
                } else {
                    self.t("尚未填写命令", "No command yet")
                };
                row()
                    .id(row_id)
                    .flex_none()
                    .w_full()
                    .gap(px(8.))
                    .px(px(9.))
                    .py(px(8.))
                    .rounded_lg()
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(if highlighted || selected {
                        p.accent
                    } else {
                        p.line
                    }))
                    .bg(rgb(if selected { p.active } else { p.rail }))
                    .when(highlighted && !selected, |el| el.bg(rgb(p.hover)))
                    .when(!selected, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                    .child(
                        row()
                            .size(px(30.))
                            .justify_center()
                            .flex_none()
                            .bg(rgb(p.panel))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(rgb(p.line))
                            .child(icon(TEMPLATE_ICON, 16., p.accent)),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(2.))
                            .child(
                                text(&item.name, 13., p.text)
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD),
                            )
                            .child(
                                text(subtitle, 12., p.muted)
                                    .when(!item.command.is_empty(), |el| {
                                        el.font_family(self.prefs.appearance.mono_font().to_owned())
                                    })
                                    .truncate(),
                            ),
                    )
                    .child(
                        p.badge(&scope)
                            .rounded_full()
                            .max_w(px(85.))
                            .truncate()
                            .when(selected, |el| el.text_color(rgb(p.accent)).bg(rgb(p.panel))),
                    )
                    .child(icon(CHEVRON, 14., p.muted))
                    .tooltip(p.tip(format!("{} · {scope}", item.name)))
                    .on_click(cx.listener(move |ui, _, _, cx| ui.select_template(Some(key), cx)))
            }));
        col()
            .when(narrow, |el| el.w_full().max_h(px(150.)))
            .when(!narrow, |el| {
                el.w(relative(0.34))
                    .min_w(px(260.))
                    .max_w(px(320.))
                    .max_h_full()
            })
            .flex_none()
            .rounded_lg()
            .overflow_hidden()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_sm()
            .child(header)
            .child(list)
    }

    fn template_actions(&self, p: Theme, cx: &Context<Self>) -> Div {
        let form = &self.templates;
        let area = col()
            .flex_none()
            .gap(px(9.))
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(p.line));
        if form.pending.is_some() {
            return div();
        }
        if form.scope == Scope::Project(None) {
            let message = if self.prefs.projects.is_empty() {
                self.t("请先创建项目", "Create a project first")
            } else {
                self.t("请选择目标项目", "Select a target project")
            };
            return area.child(text(message, 12., p.sub));
        }
        if form.value(Field::Command).trim().is_empty() {
            let message = if form.scope == Scope::Global {
                self.t(
                    "尚未填写命令，不能复制或填入。",
                    "Add and save a command to copy or insert it.",
                )
            } else {
                self.t(
                    "项目和会话模板需要填写命令。",
                    "Project and session templates require a command.",
                )
            };
            return area.child(text(message, 12., p.sub));
        }
        let dirty = form.dirty(&self.prefs);
        let mut area = area;
        let preview = form.draft().preview(&self.prefs);
        match &preview {
            Ok(command) => {
                area = area
                    .child(text(self.t("变量预览", "Preview"), 12., p.sub))
                    .child(
                        text(command, 13., p.text)
                            .font_family(self.prefs.appearance.mono_font().to_owned())
                            .bg(rgb(p.bg))
                            .rounded_md()
                            .p(px(8.))
                            .overflow_hidden(),
                    );
            }
            Err(message) => {
                area = area.child(text(*message, 12., p.red));
            }
        }
        let Some(item) = form.saved(&self.prefs) else {
            return area.child(text(
                self.t(
                    "请先保存。离开此页将放弃未保存的修改。",
                    "Save before leaving this page or your changes will be lost.",
                ),
                12.,
                p.sub,
            ));
        };
        let Some(id) = form.id else {
            return area;
        };
        let can_copy = !dirty && preview.is_ok() && form.scope.available(self.template_session());
        let target = self
            .template_shell()
            .map(|tab| tab.id)
            .filter(|_| can_copy && form.picker.is_none());
        if dirty {
            area = area.child(text(
                self.t(
                    "请先保存修改后再使用。",
                    "Save changes before using this template.",
                ),
                12.,
                p.muted,
            ));
        } else if !item.visible_to(self.project_id()) {
            area = area.child(text(
                self.t(
                    "模板属于其他项目，可复制。请先切换到对应项目再填入。",
                    "Copy is available. Switch to this template’s project to insert it.",
                ),
                12.,
                p.muted,
            ));
        } else if form.scope.tab().is_some() {
            let label = if target.is_some() {
                self.t(
                    "仅填入绑定的 Shell，不发送回车。",
                    "Insert into the bound shell without sending Enter.",
                )
            } else {
                self.t(
                    "当前会话不是普通 Shell，只可复制。",
                    "Only copy is available for non-shell sessions.",
                )
            };
            area = area.child(text(label, 12., p.muted));
        } else if !self.here().any(|tab| self.compatible_shell(tab)) {
            let message = self.t(
                "请先在当前项目启动普通 Shell。CLI、SSH 和备用屏幕不支持填入。",
                "Start a local shell in this project. CLI, SSH and alternate screens are excluded.",
            );
            area = area.child(text(message, 12., p.muted));
        } else {
            let notice = self.t(
                "原样替换本机路径和项目名，请检查引号。仅在 Shell 提示符下填入，不发送回车。",
                "Check quoting of paths and names. Insert only at a shell prompt; Enter is not sent.",
            );
            area = area
                .child(text(
                    self.t("填入目标 · 仅本次", "Target · this time only"),
                    12.,
                    p.sub,
                ))
                .child(self.template_picker(Picker::Shell, p, cx))
                .child(text(notice, 12., p.sub));
        }
        area.child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    p.button("copy-template", self.t("复制", "Copy"))
                        .when(!can_copy, |el| el.opacity(0.45).cursor_default())
                        .when(can_copy, |el| {
                            el.on_click(
                                cx.listener(move |ui, _, _, cx| ui.use_template(id, None, cx)),
                            )
                        }),
                )
                .child(
                    p.button("insert-template", self.t("填入 Shell", "Insert into shell"))
                        .when(target.is_none(), |el| {
                            el.opacity(0.45).cursor_default().tooltip(p.tip(self.t(
                                "请先保存模板并选中运行中的 Shell",
                                "Save and select a running shell first",
                            )))
                        })
                        .when_some(target, |el, target| {
                            el.on_click(cx.listener(move |ui, _, _, cx| {
                                ui.use_template(id, Some(target), cx)
                            }))
                        }),
                ),
        )
    }

    fn template_header(&self, p: Theme, cx: &Context<Self>) -> Div {
        let form = &self.templates;
        let header = col()
            .flex_none()
            .gap(px(4.))
            .px(px(14.))
            .py(px(12.))
            .border_b_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.rail));
        if let Some(pending) = form.pending {
            let (message, verb) = match pending {
                Pending::Discard(_) => (
                    self.t("放弃未保存的修改？", "Discard unsaved changes?"),
                    self.t("放弃", "Discard"),
                ),
                Pending::Delete(_) => (
                    self.t("确认删除此模板？", "Delete this template?"),
                    self.t("确认删除", "Delete"),
                ),
            };
            return header.child(
                row()
                    .gap(px(8.))
                    .child(text(message, 13., p.text).min_w_0().flex_1())
                    .child(
                        p.button("cancel-template", self.t("取消", "Cancel"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.templates.pending = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        p.button("confirm-template", verb)
                            .text_color(rgb(p.red))
                            .on_click(cx.listener(|ui, _, _, cx| ui.confirm_template(cx))),
                    ),
            );
        }
        let editing = form.id.is_some();
        let title = if editing {
            self.t("编辑模板", "Edit template")
        } else {
            self.t("新建模板", "New template")
        };
        let enabled = form.dirty(&self.prefs)
            && form.scope.available(self.template_session())
            && form.draft().content_valid()
            && self.preedit.is_empty();
        let hint = if form.scope == Scope::Global && form.value(Field::Command).trim().is_empty() {
            self.t(
                "全局模板可以只填名称，稍后再补充命令。",
                "Save a name now and add the command later.",
            )
        } else {
            self.t(
                "保存后可复制或填入 Shell，不自动执行。",
                "Save to copy or insert without running.",
            )
        };
        let save = self.t("确认保存", "Save");
        header
            .child(
                row()
                    .gap(px(7.))
                    .child(
                        text(title, 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(editing, |el| {
                        el.child(
                            p.button("cancel-template-edit", self.t("取消编辑", "Cancel"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.select_template(None, cx))),
                        )
                    })
                    .when(enabled, |el| {
                        el.child(
                            p.primary("save-template")
                                .h(px(32.))
                                .text_size(px(13.))
                                .px(px(13.))
                                .child(save)
                                .tooltip(p.tip(self.t("保存  Ctrl+S", "Save  Ctrl+S")))
                                .on_click(cx.listener(|ui, _, _, cx| ui.save_template(cx))),
                        )
                    })
                    .when(!enabled, |el| {
                        el.child(
                            row()
                                .h(px(32.))
                                .px(px(13.))
                                .bg(rgb(p.hover))
                                .rounded_md()
                                .child(text(save, 13., p.muted)),
                        )
                    })
                    .when_some(
                        form.id.filter(|_| form.saved(&self.prefs).is_some()),
                        |el, id| {
                            el.child(
                                p.button("delete-template", self.t("删除", "Delete"))
                                    .text_color(rgb(p.red))
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.preedit.clear();
                                        ui.templates.focus(None);
                                        ui.templates.pending = Some(Pending::Delete(id));
                                        cx.notify();
                                    })),
                            )
                        },
                    ),
            )
            .child(text(hint, 12., p.muted).truncate())
    }

    fn template_form(&self, p: Theme, cx: &Context<Self>) -> Div {
        let form = &self.templates;
        let dirty = form.dirty(&self.prefs);
        let header = self.template_header(p, cx);
        let command_label = if form.scope == Scope::Global {
            self.t("命令（可选）", "Command (optional)")
        } else {
            self.t("命令（必填）", "Command (required)")
        };
        let label = |s: &'static str| {
            col()
                .flex_none()
                .gap(px(6.))
                .child(text(s, 12., p.text).font_weight(FontWeight::SEMIBOLD))
        };
        let body = col()
            .id("template-fields")
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&form.form_scroll)
            .gap(px(13.))
            .p(px(16.))
            .child(label(self.t("名称", "Name")).child(self.template_input(
                Field::Name,
                self.t("例如：启动后端服务", "Example: Start backend"),
                p,
                cx,
            )))
            .child(label(command_label).child(self.template_input(
                Field::Command,
                self.t(
                    "支持 ${projectPath}, ${projectName}",
                    "Supports ${projectPath}, ${projectName}",
                ),
                p,
                cx,
            )))
            .child(
                label(self.t("描述", "Description")).child(self.template_input(
                    Field::Description,
                    self.t("可选", "Optional"),
                    p,
                    cx,
                )),
            )
            .child(
                row()
                    .items_start()
                    .flex_none()
                    .gap(px(14.))
                    .child(
                        label(self.t("作用域", "Scope"))
                            .flex_1()
                            .min_w_0()
                            .child(self.template_picker(Picker::Scope, p, cx)),
                    )
                    .when(matches!(form.scope, Scope::Project(_)), |el| {
                        el.child(
                            label(self.t("目标项目", "Target project"))
                                .flex_1()
                                .min_w_0()
                                .child(self.template_picker(Picker::Project, p, cx)),
                        )
                    }),
            )
            .when(form.id.is_some(), |el| {
                el.child(
                    text(
                        self.t(
                            "编辑时作用域已锁定。如需变更，请新建模板。",
                            "Scope is locked. Create a new template to change it.",
                        ),
                        12.,
                        p.muted,
                    )
                    .flex_none(),
                )
            })
            .when_some(form.scope.tab(), |el, tab| {
                let live = form.scope.available(self.template_session());
                let label = if live {
                    format!(
                        "{} #{} · {}",
                        self.t("绑定会话", "Bound to session"),
                        tab,
                        self.t("仅保留至会话结束", "Cleared on exit")
                    )
                } else {
                    self.t(
                        "会话已结束，不能保存到其他会话。",
                        "Session ended. Cannot save to another tab.",
                    )
                    .to_owned()
                };
                el.child(
                    text(label, 12., if live { p.sub } else { p.red })
                        .flex_none()
                        .p(px(10.))
                        .rounded_md()
                        .bg(rgb(p.rail)),
                )
            })
            .when_some(form.error, |el, error| {
                el.child(text(error, 12., p.red).flex_none())
            })
            .when(form.id.is_some() || dirty || form.pending.is_some(), |el| {
                el.child(self.template_actions(p, cx))
            });
        col()
            .flex_1()
            .w_full()
            .min_h_0()
            .min_w_0()
            .max_h_full()
            .rounded_lg()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .shadow_sm()
            .child(header)
            .child(body)
    }

    pub fn templates_page(&self, p: Theme, width: gpui::Pixels, cx: &Context<Self>) -> Div {
        let narrow = width <= px(720.);
        let search = self
            .template_input(
                Field::Search,
                self.t("搜索模板或项目", "Search templates or projects"),
                p,
                cx,
            )
            .flex_1()
            .max_w(px(340.));
        col()
            .flex_1()
            .min_h_0()
            .child(
                self.settings_heading(
                    self.t("命令模板", "Command templates"),
                    self.t(
                        "管理全局、项目与当前会话的命令模板。",
                        "Manage global, project and current session templates.",
                    ),
                    p,
                    cx,
                )
                .child(
                    row()
                        .gap(px(12.))
                        .child(search)
                        .child(self.template_filters(p, cx)),
                ),
            )
            .child(
                div()
                    .flex()
                    .when(narrow, |el| el.flex_col())
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .gap(px(16.))
                    .px(px(16.))
                    .py(px(20.))
                    .child(self.template_list(narrow, p, cx))
                    .child(self.template_form(p, cx)),
            )
    }
}
