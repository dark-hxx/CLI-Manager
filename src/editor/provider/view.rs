use super::{ClaudeRole, Draft, Editor, Field, Form, RolePart, Side, Tool, Workspace};
use crate::style::*;
use gpui::{
    Context, Div, ElementInputHandler, FontWeight, MouseButton, canvas, div, prelude::*, px, rgb,
    rgba, uniform_list,
};

fn heading(label: impl Into<String>, p: Theme) -> Div {
    text(label, 14., p.text)
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(px(20.))
}

fn hint(label: &'static str, p: Theme) -> Div {
    text(label, 12., p.sub).line_height(px(17.))
}

impl Workspace {
    // 不使用 line_field 显示密钥，避免把明文或 IME 组字交给 GPUI 文本绘制。
    pub(crate) fn secret_input(
        &self,
        key: &super::KeyInput,
        active: bool,
        placeholder: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let focus = self.focus.clone();
        let input = cx.entity();
        let view = input.clone();
        let caret = canvas(
            move |bounds, _, cx| view.update(cx, |ui, _| ui.cursor = Some(bounds)),
            move |bounds, _, window, cx| {
                window.handle_input(&focus, ElementInputHandler::new(bounds, input), cx);
            },
        )
        .w(px(1.5))
        .h(px(17.))
        .flex_none()
        .bg(rgb(p.accent));
        let n = if active { key.cursor } else { key.value.len() };
        row()
            .flex_1()
            .min_w_0()
            .h(px(36.))
            .px(px(11.))
            .rounded_lg()
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(if active { p.accent } else { p.line }))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(
                row()
                    .min_w_0()
                    .overflow_hidden()
                    .justify_end()
                    .when(active && key.all, |el| el.bg(rgb(p.active)))
                    .child(text("•".repeat(n), 14., p.text).flex_none()),
            )
            .when(active, |el| el.child(caret))
            .when(n < key.value.len(), |el| {
                el.child(text("•".repeat(key.value.len() - n), 14., p.text).truncate())
            })
            .when(key.value.is_empty(), |el| {
                el.child(text(placeholder, 13., p.muted).truncate())
            })
    }

    fn managed_field(
        &self,
        form: &Form,
        field: Field,
        placeholder: &'static str,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let active = form.active == field;
        if let Some(code) = form.codes.get(&field) {
            use super::code::Slot;
            let (slot, height) = match field {
                Field::Headers => (Slot::Headers, 84.),
                Field::Body => (Slot::Body, 84.),
                Field::Notes => (
                    Slot::Notes,
                    (code.buffer.lines.len().clamp(3, 7) * 21 + 12) as f32,
                ),
                _ => (Slot::Document, 220.),
            };
            return self.code_box(slot, code, active, height, p, cx);
        }
        let line = &form.fields[&field];
        let height = 36.;
        let content = if field == Field::Key {
            self.secret_input(&form.key, form.active == Field::Key, placeholder, p, cx)
        } else if active {
            self.line_field(line, placeholder, p, cx)
                .h(px(height))
                .bg(rgb(p.bg))
                .rounded_lg()
        } else {
            let empty = line.query.is_empty();
            let value = if empty {
                placeholder.to_owned()
            } else {
                form.value(field)
            };
            let label = text(value, 13.5, if empty { p.muted } else { p.text });
            row()
                .flex_1()
                .min_w_0()
                .h(px(height))
                .px(px(11.))
                .bg(rgb(p.bg))
                .rounded_lg()
                .border_1()
                .border_color(rgb(p.line))
                .overflow_hidden()
                .child(label.truncate())
        };
        row()
            .w_full()
            .gap(px(5.))
            .child(
                row()
                    .id(format!("provider-input-{field:?}"))
                    .flex_1()
                    .min_w_0()
                    .cursor_text()
                    .child(content)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |ui, _, window, cx| {
                            if let Some(Editor {
                                draft: Draft::Managed(form),
                                ..
                            }) = &mut ui.editor
                            {
                                if form.active != field {
                                    ui.preedit.clear();
                                }
                                form.active = field;
                                form.key_menu = false;
                                form.auth_menu = false;
                                form.showing = false;
                                window.focus(&ui.focus, cx);
                                cx.notify();
                            }
                        }),
                    ),
            )
            .when(
                matches!(field, Field::Mapping(_, Side::Target))
                    && !form.remote.is_empty()
                    && !line.query.is_empty(),
                |el| {
                    el.child(
                        p.icon_button(format!("clear-{field:?}"), CROSS)
                            .size(px(24.))
                            .tooltip(p.tip(self.t("清空目标模型", "Clear target model")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(Editor {
                                    draft: Draft::Managed(f),
                                    ..
                                }) = &mut ui.editor
                                {
                                    ui.preedit.clear();
                                    f.fields.insert(field, Default::default());
                                    f.active = field;
                                    f.refresh_choices(false);
                                    f.showing = true;
                                    cx.notify();
                                }
                            })),
                    )
                },
            )
            .when(
                field.model_choice()
                    && (!matches!(field, Field::Mapping(..)) || !form.remote.is_empty())
                    && (!form.models.is_empty()
                        || form
                            .fields
                            .iter()
                            .any(|(id, line)| id.model_choice() && !line.query.is_empty())),
                |el| {
                    el.child(
                        p.icon_button(format!("show-provider-models-{field:?}"), DOWN)
                            .size(px(34.))
                            .bg(rgb(p.active))
                            .tooltip(p.tip(self.t("选择模型  F4", "Choose model  F4")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if let Some(Editor {
                                    draft: Draft::Managed(form),
                                    ..
                                }) = &mut ui.editor
                                {
                                    ui.preedit.clear();
                                    form.showing = !form.showing || form.active != field;
                                    form.active = field;
                                    if form.showing {
                                        form.refresh_choices(true);
                                        form.showing = !form.models.is_empty();
                                    }
                                    cx.notify();
                                }
                            })),
                    )
                },
            )
    }

    fn model_choices(&self, form: &Form, p: Theme, cx: &Context<Self>) -> Div {
        let options = col()
            .h(px(10. + form.models.len().min(5) as f32 * 29.))
            .p(px(4.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.bg))
            .child(
                uniform_list(
                    "managed-model-list",
                    form.models.len(),
                    cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                        let Some(Editor {
                            draft: Draft::Managed(form),
                            ..
                        }) = &ui.editor
                        else {
                            return Vec::new();
                        };
                        range
                            .filter_map(|index| {
                                let name = form.models.get(index)?;
                                let current = index == form.highlighted;
                                Some(
                                    row()
                                        .id(("provider-model", index))
                                        .flex_none()
                                        .h(px(29.))
                                        .px(px(8.))
                                        .rounded_md()
                                        .cursor_pointer()
                                        .when(current, |el| el.bg(rgb(p.active)))
                                        .hover(move |s| s.bg(rgb(p.hover)))
                                        .child(
                                            text(
                                                name,
                                                13.,
                                                if current { p.accent } else { p.text },
                                            )
                                            .flex_1()
                                            .min_w_0()
                                            .truncate(),
                                        )
                                        .when(form.get(form.active) == name, |el| {
                                            el.child(icon(CHECK, 13., p.accent))
                                        })
                                        .child(
                                            text(form.group(name), 10.5, p.muted)
                                                .ml(px(5.))
                                                .flex_none(),
                                        )
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            if let Some(Editor {
                                                draft: Draft::Managed(form),
                                                ..
                                            }) = &mut ui.editor
                                            {
                                                form.select(index);
                                                cx.notify();
                                            }
                                        })),
                                )
                            })
                            .collect()
                    }),
                )
                .track_scroll(&form.menu)
                .size_full(),
            );
        col()
            .flex_none()
            .gap(px(4.))
            .child(hint(
                if form.remote.is_empty() {
                    self.t("本地候选 · 未向接口核实", "Local suggestions · unverified")
                } else {
                    self.t("当前接口返回的模型", "Models from this endpoint")
                },
                p,
            ))
            .child(options)
    }

    fn provider_key_row(&self, form: &Form, p: Theme, cx: &Context<Self>) -> Div {
        let keys = form
            .id
            .and_then(|id| self.prefs.providers.iter().find(|item| item.id == id))
            .and_then(|item| item.managed.as_ref())
            .map(|m| m.keys.as_slice())
            .unwrap_or_default();
        let selected = keys.iter().find(|k| Some(k.id) == form.selected_key);
        let info = if form.remove_key {
            self.t(
                "保存后移除原密钥。输入新密钥将取消移除。",
                "Saving removes the stored key. Entering a new key cancels removal.",
            )
        } else if form.key_count > 1 {
            self.t("留空保留原密钥，输入仅替换所选项，不改变激活状态。",
                "Leave blank to keep all keys. Enter a key to replace the selected one without activating it.")
        } else if form.needs_new_key() {
            self.t(
                "请求 URL 已修改，必须重新输入密钥或移除原密钥。",
                "Endpoint changed. Enter a new key or remove the stored one.",
            )
        } else if form.key_count != 0 {
            self.t(
                "已存密钥不会回显。留空保留原密钥，填写则替换。",
                "Stored key hidden. Leave blank to retain it, or enter a replacement.",
            )
        } else {
            self.t(
                "密钥可稍后补充。点击「获取模型」才向请求 URL 查询模型。",
                "Optional. Fetch models contacts this endpoint only when clicked.",
            )
        };
        col()
            .flex_none()
            .gap(px(5.))
            .child(
                row()
                    .child(heading(self.t("API 密钥", "API key"), p).flex_1())
                    .when(form.key_count == 1, |el| {
                        el.child(
                            p.button(
                                "remove-provider-key",
                                if form.remove_key {
                                    self.t("撤销移除", "Undo removal")
                                } else {
                                    self.t("移除已存密钥", "Remove stored key")
                                },
                            )
                            .h(px(25.))
                            .text_size(px(12.))
                            .text_color(rgb(p.red))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if let Some(Editor {
                                    draft: Draft::Managed(form),
                                    error,
                                    ..
                                }) = &mut ui.editor
                                {
                                    ui.preedit.clear();
                                    form.key = Default::default();
                                    form.remove_key = !form.remove_key;
                                    form.active = Field::Key;
                                    form.changed();
                                    *error = None;
                                    cx.notify();
                                }
                            })),
                        )
                    }),
            )
            .child(hint(info, p).when(form.needs_new_key(), |el| el.text_color(rgb(p.red))))
            .child(
                row()
                    .gap(px(6.))
                    .child(col().flex_1().min_w_0().child(self.managed_field(
                        form,
                        Field::Key,
                        self.t("粘贴 API 密钥（可留空）", "Paste API key (optional)"),
                        p,
                        cx,
                    )))
                    .when_some(selected, |el, k| {
                        el.child(
                            p.button("provider-edit-key", "")
                                .max_w(px(190.))
                                .child(text(&k.label, 13., p.text).truncate())
                                .child(icon(DOWN, 14., p.sub))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(Editor {
                                        draft: Draft::Managed(f),
                                        ..
                                    }) = &mut ui.editor
                                    {
                                        f.key_menu = !f.key_menu;
                                        f.showing = false;
                                        cx.notify();
                                    }
                                })),
                        )
                    }),
            )
            .when(form.key_menu, |el| {
                el.child(
                    col()
                        .id("edit-key-options")
                        .max_h(px(148.))
                        .overflow_y_scroll()
                        .rounded_md()
                        .bg(rgb(p.bg))
                        .children(keys.iter().map(|k| {
                            let id = k.id;
                            let status = if k.active {
                                self.t("当前", "Active")
                            } else if k.enabled {
                                ""
                            } else {
                                self.t("已禁用", "Disabled")
                            };
                            row()
                                .id(("edit-key-choice", id))
                                .cursor_pointer()
                                .h(px(32.))
                                .px(px(10.))
                                .gap(px(8.))
                                .flex_none()
                                .hover(move |s| s.bg(rgb(p.hover)))
                                .when(Some(id) == form.selected_key, |el| {
                                    el.child(icon(CHECK, 14., p.accent))
                                })
                                .child(text(&k.label, 13., p.text).flex_1().truncate())
                                .child(text(status, 12., p.sub))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if let Some(Editor {
                                        draft: Draft::Managed(f),
                                        error,
                                        ..
                                    }) = &mut ui.editor
                                    {
                                        f.key_menu = false;
                                        if f.selected_key != Some(id) {
                                            ui.preedit.clear();
                                            f.selected_key = Some(id);
                                            f.active = Field::Key;
                                            f.key = Default::default();
                                            f.changed();
                                            *error = None;
                                        }
                                        cx.notify();
                                    }
                                }))
                        })),
                )
            })
    }

    fn claude_auth(&self, form: &Form, p: Theme, cx: &Context<Self>) -> Div {
        let name = |token| {
            if token {
                "ANTHROPIC_AUTH_TOKEN"
            } else {
                "ANTHROPIC_API_KEY"
            }
        };
        col()
            .gap(px(6.))
            .mt(px(6.))
            .child(heading(self.t("认证字段", "Authentication field"), p))
            .child(
                row()
                    .id("select-auth")
                    .cursor_pointer()
                    .px(px(11.))
                    .h(px(36.))
                    .bg(rgb(p.bg))
                    .rounded_md()
                    .child(text(name(form.token), 13., p.text).flex_1())
                    .child(icon(DOWN, 14., p.sub))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if let Some(Editor {
                            draft: Draft::Managed(f),
                            ..
                        }) = &mut ui.editor
                        {
                            f.auth_menu = !f.auth_menu;
                            f.key_menu = false;
                            cx.notify();
                        }
                    })),
            )
            .when(form.auth_menu, |el| {
                el.children([true, false].map(|token| {
                    row()
                        .id(("auth-option", token as usize))
                        .h(px(34.))
                        .cursor_pointer()
                        .px(px(11.))
                        .rounded_md()
                        .bg(rgb(p.bg))
                        .hover(move |s| s.bg(rgb(p.hover)))
                        .child(text(
                            name(token),
                            13.,
                            if token == form.token {
                                p.accent
                            } else {
                                p.text
                            },
                        ))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(Editor {
                                draft: Draft::Managed(f),
                                ..
                            }) = &mut ui.editor
                            {
                                f.auth_menu = false;
                                f.token = token;
                                f.replace_models(Vec::new());
                                f.fetching = None;
                                cx.notify();
                            }
                        }))
                }))
            })
            .child(
                row()
                    .id("use-full-url")
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(
                        row()
                            .w(px(35.))
                            .h(px(20.))
                            .p(px(3.))
                            .rounded_full()
                            .bg(rgb(if form.full_url { p.primary } else { p.muted }))
                            .when(form.full_url, |el| el.justify_end())
                            .child(div().size(px(14.)).rounded_full().bg(rgb(0xffffff))),
                    )
                    .child(text(
                        self.t(
                            "完整请求地址（以 /v1/messages 结尾）",
                            "Full request URL (ending in /v1/messages)",
                        ),
                        13.,
                        p.text,
                    ))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if let Some(Editor {
                            draft: Draft::Managed(f),
                            ..
                        }) = &mut ui.editor
                        {
                            f.full_url = !f.full_url;
                            f.replace_models(Vec::new());
                            f.fetching = None;
                            cx.notify();
                        }
                    })),
            )
    }

    fn role_section(&self, form: &Form, p: Theme, cx: &Context<Self>) -> Div {
        let title = self.t("角色模型", "Role models");
        let detail = self.t(
            "Sonnet / Opus / Fable / Haiku / 子代理",
            "Sonnet / Opus / Fable / Haiku / Subagent",
        );
        let open = form.roles_open;
        col().flex_none().child(
            row()
                .id("provider-roles")
                .gap(px(9.))
                .px(px(9.))
                .h(px(40.))
                .rounded_md()
                .cursor_pointer()
                .bg(rgb(p.bg))
                .hover(move |s| s.bg(rgb(p.hover)))
                .child(icon(if open { DOWN } else { CHEVRON }, 15., p.sub))
                .child(heading(title, p).flex_none())
                .child(text(detail, 12., p.muted).min_w_0().truncate())
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if let Some(Editor {
                        draft: Draft::Managed(form),
                        form_scroll,
                        ..
                    }) = &mut ui.editor
                    {
                        ui.preedit.clear();
                        form.showing = false;
                        form.roles_open = !open;
                        if open {
                            form.active = Field::Model;
                        } else {
                            form.active = Field::Role(ClaudeRole::Sonnet, RolePart::Request);
                            form_scroll.scroll_to_item(6);
                        }
                        cx.notify();
                    }
                })),
        )
    }

    fn role_head(&self, form: &Form, p: Theme, cx: &Context<Self>) -> Div {
        let enabled = form.seed().is_some();
        let title = self.t(
            "角色 · 显示名称 · 请求模型",
            "Role · Display name · Request model",
        );
        let note = self.t(
            "留空继承专属或公共设置。1M 为长上下文标记，需模型支持。",
            "Leave empty to inherit configured values. 1M requires model support.",
        );
        let tip = self.t(
            "用主模型或首个已填模型覆盖所有角色与显示名，保留各自的 1M 选择。",
            "Replace every role and label with the main or first entered model. Keep 1M choices.",
        );
        let fill = p
            .button("provider-fill-roles", self.t("一键填充", "Fill all roles"))
            .tooltip(p.tip(tip))
            .when(!enabled, |el| el.opacity(0.45).cursor_default())
            .when(enabled, |el| {
                el.on_click(cx.listener(|ui, _, _, cx| {
                    if let Some(Editor {
                        draft: Draft::Managed(form),
                        error,
                        ..
                    }) = &mut ui.editor
                    {
                        ui.preedit.clear();
                        *error = None;
                        form.fill_roles();
                        cx.notify();
                    }
                }))
            });
        row()
            .flex_none()
            .gap(px(10.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(heading(title, p))
                    .child(hint(note, p)),
            )
            .child(fill)
    }

    fn one_m_toggle(&self, form: &Form, field: Field, p: Theme, cx: &Context<Self>) -> Div {
        let selected = form.one_m.contains(&field);
        let enabled = !form.get(field).trim().is_empty();
        row().w(px(55.)).flex_none().justify_end().child(
            row()
                .id(format!("provider-1m-{field:?}"))
                .gap(px(4.))
                .h(px(32.))
                .cursor_pointer()
                .child(
                    row()
                        .size(px(14.))
                        .rounded_sm()
                        .border_1()
                        .border_color(rgb(if selected { p.primary } else { p.muted }))
                        .when(selected, |el| {
                            el.bg(rgb(p.primary)).child(icon(CHECK, 12., p.on_primary))
                        }),
                )
                .child(text("1M", 12., if selected { p.accent } else { p.sub }))
                .when(!enabled, |el| el.opacity(0.45).cursor_default())
                .when(enabled, |el| {
                    el.on_click(cx.listener(move |ui, _, _, cx| {
                        if let Some(Editor {
                            draft: Draft::Managed(form),
                            error,
                            ..
                        }) = &mut ui.editor
                        {
                            if !form.one_m.remove(&field) {
                                form.one_m.insert(field);
                            }
                            form.generate();
                            form.showing = false;
                            *error = None;
                            cx.notify();
                        }
                    }))
                }),
        )
    }

    fn role_row(&self, form: &Form, role: ClaudeRole, p: Theme, cx: &Context<Self>) -> Div {
        let label = match role {
            ClaudeRole::Sonnet => "Sonnet",
            ClaudeRole::Opus => "Opus",
            ClaudeRole::Fable => "Fable",
            ClaudeRole::Haiku => "Haiku",
            ClaudeRole::Subagent => self.t("子代理", "Subagent"),
        };
        let request = Field::Role(role, RolePart::Request);
        let left = if role == ClaudeRole::Subagent {
            text(
                self.t("不显示在模型菜单", "Hidden from model menu"),
                12.,
                p.muted,
            )
            .truncate()
        } else {
            self.managed_field(
                form,
                Field::Role(role, RolePart::Label),
                self.t("显示名称", "Display name"),
                p,
                cx,
            )
        };
        row()
            .flex_none()
            .items_start()
            .gap(px(8.))
            .child(
                row()
                    .w(px(76.))
                    .h(px(36.))
                    .flex_none()
                    .child(text(label, 13., p.sub)),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .h(px(36.))
                    .justify_center()
                    .child(left),
            )
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(self.managed_field(
                        form,
                        request,
                        self.t("请求模型", "Request model"),
                        p,
                        cx,
                    ))
                    .when(form.showing && form.active == request, |el| {
                        el.child(self.model_choices(form, p, cx))
                    }),
            )
            .child(if role == ClaudeRole::Haiku {
                div().w(px(55.)).flex_none()
            } else {
                self.one_m_toggle(form, request, p, cx)
            })
    }

    fn provider_draft_preview(&self, form: &Form, p: Theme) -> Div {
        let preview = form.managed().map_err(str::to_owned).and_then(|managed| {
            let id = form.id.unwrap_or_else(|| self.prefs.next_id());
            managed.preview_draft(form.tool, id, &form.value(Field::Common), form.lang)
        });
        let hint_text = self.t(
            "草稿生效配置 · 不含密钥，不写入 CLI 主目录。映射仅在启动时应用一次。",
            "Effective draft · No API key or CLI home writes. Mapping is applied once at launch.",
        );
        let content = match preview {
            Ok(raw) => text(raw, 13., p.text)
                .font_family(self.prefs.appearance.mono_font().to_owned())
                .line_height(px(20.))
                .flex_none(),
            Err(error) => text(error, 13., p.red),
        };
        col()
            .min_h_0()
            .h(px(385.))
            .max_h_full()
            .p(px(16.))
            .gap(px(10.))
            .child(hint(hint_text, p).flex_none())
            .child(
                col()
                    .id("provider-draft-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(12.))
                    .rounded_lg()
                    .bg(rgb(p.bg))
                    .child(content),
            )
    }

    pub(in crate::editor) fn managed_view(
        &self,
        e: &Editor,
        form: &Form,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let codex = form.tool == Tool::Codex;
        let title = if form.id.is_some() {
            self.t("编辑供应商", "Edit provider")
        } else {
            self.t("新增供应商", "New provider")
        };
        let protocol = if codex {
            self.t("Responses（原生）", "Responses (native)")
        } else {
            self.t("Anthropic Messages（原生）", "Anthropic Messages (native)")
        };
        let format = if codex { "TOML" } else { "JSON" };

        let field = |id, placeholder| self.managed_field(form, id, placeholder, p, cx);
        let section =
            |name: &'static str| col().flex_1().min_w_0().gap(px(6.)).child(heading(name, p));
        let pair = || row().items_start().gap(px(16.)).flex_none();
        let header = row()
            .px(px(16.))
            .h(px(60.))
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(
                text(title, 17., p.text)
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                p.button(
                    "provider-draft-preview",
                    if form.previewing {
                        self.t("返回编辑", "Back to edit")
                    } else {
                        self.t("生效预览", "Effective preview")
                    },
                )
                .h(px(30.))
                .mr(px(10.))
                .text_size(px(12.))
                .on_click(cx.listener(|ui, _, _, cx| {
                    if let Some(Editor {
                        draft: Draft::Managed(form),
                        ..
                    }) = &mut ui.editor
                    {
                        ui.preedit.clear();
                        form.showing = false;
                        form.previewing = !form.previewing;
                        cx.notify();
                    }
                })),
            )
            .child(
                p.icon_button("close-edit", CROSS)
                    .size(px(32.))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.cancel_provider_form(cx);
                        cx.notify();
                    })),
            );
        let name_row = col()
            .flex_none()
            .gap(px(6.))
            .child(
                row()
                    .gap(px(4.))
                    .child(heading(self.t("名称", "Name"), p))
                    .child(text("*", 14., p.red)),
            )
            .child(field(
                Field::Name,
                self.t("例如：公司代理", "Example: Company gateway"),
            ));
        let endpoint = pair()
            .child(
                section(self.t("API 请求 URL", "API request URL"))
                    .child(field(Field::Url, "https://api.example.com")),
            )
            .child(
                section(self.t("模型", "Model"))
                    .child(
                        row()
                            .gap(px(5.))
                            .child(field(
                                Field::Model,
                                if codex {
                                    self.t("例如：gpt-5", "Example: gpt-5")
                                } else {
                                    self.t(
                                        "例如：claude-sonnet-4-20250514",
                                        "Example: claude-sonnet-4-20250514",
                                    )
                                },
                            ))
                            .when(!codex, |el| {
                                el.child(self.one_m_toggle(form, Field::Model, p, cx))
                            }),
                    )
                    .when(form.showing && form.active == Field::Model, |el| {
                        el.child(self.model_choices(form, p, cx))
                    }),
            );
        let details = pair()
            .child(
                section(self.t("官网地址", "Website"))
                    .child(field(Field::Website, "https://example.com")),
            )
            .child(section(self.t("分类", "Category")).child(field(
                Field::Category,
                self.t(
                    "例如：官方 / 聚合 / 自建",
                    "Official / Aggregator / Self-hosted",
                ),
            )));
        let format_row = col()
            .flex_none()
            .gap(px(5.))
            .child(heading(self.t("上游格式", "Upstream protocol"), p))
            .child(hint(
                self.t(
                    "直连仅支持当前 CLI 的原生请求协议。",
                    "Direct connections support only the native CLI protocol.",
                ),
                p,
            ))
            .child(
                row()
                    .h(px(36.))
                    .px(px(11.))
                    .bg(rgb(p.bg))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(text(protocol, 13.5, p.text).flex_1())
                    .child(text(self.t("只读", "Read-only"), 12., p.muted)),
            );
        let format_row = format_row.when(!codex, |el| el.child(self.claude_auth(form, p, cx)));
        let mapping = col().flex_none().gap(px(6.)).child(
            row()
                .gap(px(8.))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(heading(self.t("模型映射", "Model mapping"), p))
                        .child(hint(
                            self.t(
                                "将 CLI 模型名映射到供应商实际请求的模型名。",
                                "Map CLI model names to models provided by the upstream service.",
                            ),
                            p,
                        )),
                )
                .child(
                    p.button("add-model-mapping", "")
                        .bg(rgb(p.active))
                        .text_color(rgb(p.accent))
                        .child(icon(ADD, 14., p.accent))
                        .child(self.t("添加模型", "Add model"))
                        .on_click(cx.listener(|ui, _, window, cx| {
                            if let Some(Editor {
                                draft: Draft::Managed(form),
                                form_scroll,
                                error,
                                ..
                            }) = &mut ui.editor
                            {
                                ui.preedit.clear();
                                form.add_mapping();
                                form_scroll.scroll_to_item(form.active_row());
                                *error = None;
                                window.focus(&ui.focus, cx);
                                cx.notify();
                            }
                        })),
                )
                .child(div().flex_1())
                .child(
                    p.button("fetch-provider-models", "")
                        .h(px(27.))
                        .text_size(px(12.))
                        .mr(px(6.))
                        .bg(rgb(p.active))
                        .text_color(rgb(p.accent))
                        .child(icon(REFRESH, 13., p.accent))
                        .child(if form.fetching.is_some() {
                            self.t("获取中…", "Fetching…")
                        } else {
                            self.t("获取模型", "Fetch models")
                        })
                        .tooltip(p.tip(self.t(
                            "需要请求 URL 和密钥，将使用该密钥查询该地址。",
                            "Requires a URL and key. Authenticates to the entered endpoint.",
                        )))
                        .when(!form.can_fetch(), |el| el.opacity(0.55).cursor_default())
                        .when(form.can_fetch(), |el| {
                            el.on_click(cx.listener(|ui, _, _, cx| ui.fetch_provider_models(cx)))
                        }),
                ),
        );
        let mappings = form.mapping_ids().enumerate().map(|(index, id)| {
            let source = Field::Mapping(id, Side::Source);
            let target = Field::Mapping(id, Side::Target);
            row()
                .flex_none()
                .items_start()
                .gap(px(8.))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .when(index == 0, |el| {
                            el.child(heading(self.t("源模型", "Source model"), p))
                        })
                        .child(field(
                            source,
                            self.t("源模型 · CLI 模型名", "Source · CLI model"),
                        )),
                )
                .child(
                    row()
                        .h(px(36.))
                        .when(index == 0, |el| el.mt(px(24.)))
                        .child(icon(ARROW, 16., p.muted)),
                )
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .when(index == 0, |el| {
                            el.child(heading(self.t("目标模型", "Target model"), p))
                        })
                        .child(field(
                            target,
                            self.t("实际模型 · 供应商模型名", "Target · Provider model"),
                        ))
                        .when(form.showing && form.active == target, |el| {
                            el.child(self.model_choices(form, p, cx))
                        }),
                )
                .child(
                    p.icon_button(("delete-model-mapping", id), TRASH)
                        .when(index == 0, |el| el.mt(px(24.)))
                        .size(px(36.))
                        .tooltip(p.tip(self.t("删除映射", "Remove mapping")))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(Editor {
                                draft: Draft::Managed(form),
                                error,
                                ..
                            }) = &mut ui.editor
                            {
                                ui.preedit.clear();
                                form.remove_mapping(id);
                                *error = None;
                                cx.notify();
                            }
                        })),
                )
        });
        let agent = col()
            .flex_none()
            .gap(px(6.))
            .child(heading(self.t("自定义 User-Agent", "Custom User-Agent"), p))
            .child(hint(
                self.t(
                    "通过当前 CLI 的请求头配置传递。",
                    "Passed via native CLI headers.",
                ),
                p,
            ))
            .child(field(Field::UserAgent, "Mozilla/5.0 …"));
        let body_note = if codex {
            self.t(
                "使用 JSON 覆盖请求字段。直连 Body 支持 reasoning.effort；密钥字段由密钥管理区维护。",
                "JSON overrides. Direct Body supports reasoning.effort. Manage secrets under API keys.",
            )
        } else {
            self.t(
                "使用 JSON 覆盖请求字段。直连 Body 支持 thinking.budget_tokens；密钥单独管理。",
                "JSON overrides. Direct Body supports thinking.budget_tokens. Manage secrets separately.",
            )
        };
        let headers = col()
            .gap(px(8.))
            .flex_none()
            .child(
                pair()
                    .child(
                        section(self.t("Header 覆盖", "Header overrides"))
                            .child(field(Field::Headers, "{}")),
                    )
                    .child(
                        section(self.t("Body 覆盖", "Body overrides"))
                            .child(field(Field::Body, "{}")),
                    ),
            )
            .child(hint(body_note, p));
        let document_note = if form.codes[&Field::Document].touched {
            self.t(
                "此配置只属于当前供应商，不会被类型通用配置覆盖；敏感字段仍由密钥管理区维护。",
                "Provider-specific settings override common settings. Manage sensitive fields under API keys.",
            )
        } else {
            self.t(
                "随地址与模型生成，手动编辑后停止同步；敏感字段由密钥管理区维护。",
                "Generated until manually edited. Manage sensitive fields under API keys.",
            )
        };
        let document = col()
            .flex_none()
            .gap(px(9.))
            .child(heading(
                self.t("供应商专属配置", "Provider configuration"),
                p,
            ))
            .child(hint(format, p))
            .child(field(Field::Document, ""))
            .child(hint(document_note, p));
        let switch = row()
            .id("use-common")
            .gap(px(7.))
            .cursor_pointer()
            .child(
                row()
                    .w(px(35.))
                    .h(px(20.))
                    .p(px(3.))
                    .rounded_full()
                    .bg(rgb(if form.use_common { p.primary } else { p.muted }))
                    .when(form.use_common, |el| el.justify_end())
                    .child(div().size(px(14.)).rounded_full().bg(rgb(0xffffff))),
            )
            .child(text(
                self.t("启用通用配置", "Use common settings"),
                13.,
                p.text,
            ))
            .on_click(cx.listener(|ui, _, _, cx| {
                if let Some(Editor {
                    draft: Draft::Managed(form),
                    ..
                }) = &mut ui.editor
                {
                    ui.preedit.clear();
                    form.showing = false;
                    form.use_common = !form.use_common;
                    form.generate();
                    cx.notify();
                }
            }));
        let common = col().flex_none().gap(px(6.)).child(switch).child(
            hint(
                self.t(
                    "启用后，通用配置会作为本供应商配置的基础层。",
                    "When enabled, common settings form this provider’s base layer.",
                ),
                p,
            )
            .ml(px(43.)),
        );
        let notes = col()
            .flex_none()
            .gap(px(6.))
            .child(heading(self.t("备注", "Notes"), p))
            .child(field(Field::Notes, self.t("可选", "Optional")));
        let body = col()
            .id("managed-provider-form")
            .track_scroll(&e.form_scroll)
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .pt(px(7.))
            .pb(px(16.))
            .gap(px(11.))
            .child(name_row)
            .child(endpoint)
            .when(form.http_warning(), |el| {
                el.child(
                    row().id("allow-provider-http").cursor_pointer().gap(px(8.)).flex_none()
                        .child(row().size(px(16.)).rounded_sm().border_1().border_color(rgb(p.accent))
                            .when(form.allow_http, |b| b.bg(rgb(p.primary)).child(icon(CHECK, 13., p.on_primary))))
                        .child(text(self.t(
                            "允许此地址使用 HTTP（密钥与会话内容将以明文传输）",
                            "Allow HTTP for this URL. API keys and messages will be sent unencrypted.",
                        ), 12., p.accent).flex_1())
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(Editor { draft: Draft::Managed(form), error, .. }) = &mut ui.editor {
                                form.allow_http = !form.allow_http;
                                *error = None;
                                cx.notify();
                            }
                        }))
                )
            })
            .child(details)
            .child(
                col()
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .pt(px(12.))
                    .child(heading(self.t("高级选项", "Advanced options"), p)),
            )
            .child(self.provider_key_row(form, p, cx))
            .child(format_row)
            .when(!codex, |el| el.child(self.role_section(form, p, cx)))
            .when(form.roles_open, |el| {
                el.child(self.role_head(form, p, cx))
                    .children(ClaudeRole::ALL.map(|role| self.role_row(form, role, p, cx)))
            })
            .child(mapping)
            .children(mappings)
            .child(agent)
            .child(headers)
            .child(document)
            .child(notes)
            .child(common);
        let validation = form
            .managed()
            .map_err(str::to_owned)
            .and_then(|m| {
                m.preview_draft(
                    form.tool,
                    form.id.unwrap_or_else(|| self.prefs.next_id()),
                    form.get(Field::Common),
                    form.lang,
                )
            })
            .err();
        let mut status = col().flex_1().min_w_0();
        if let Some(error) = e.error.as_ref().or(validation.as_ref()) {
            status = status.child(text(error, 12., p.red));
        } else if (form.key_count == 0 || form.remove_key) && form.key.value.is_empty() {
            let note = self.t(
                "密钥可留空；配置就绪后才能绑定项目。",
                "A key is optional. Complete setup before linking to a project.",
            );
            status = status.child(hint(note, p));
        }
        let footer = row()
            .flex_none()
            .gap(px(10.))
            .px(px(16.))
            .py(px(12.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(status)
            .child(
                p.button("cancel-edit", self.t("取消", "Cancel"))
                    .min_w(px(70.))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.cancel_provider_form(cx);
                        cx.notify();
                    })),
            )
            .child(
                p.primary("save-edit")
                    .min_w(px(68.))
                    .h(px(33.))
                    .child(self.t("保存", "Save"))
                    .when(validation.is_some(), |el| el.opacity(0.5).cursor_default())
                    .when(validation.is_none(), |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| ui.submit_editor(cx)))
                    }),
            );
        col()
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x000000a8))
            .items_center()
            .justify_center()
            .px(px(18.))
            .py(px(14.))
            .child(
                col()
                    .w_full()
                    .max_w(px(780.))
                    .max_h_full()
                    .min_h_0()
                    .rounded_xl()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .child(header)
                    .when(!form.previewing, |el| {
                        el.child(body).child(scroll_hint(&e.form_scroll, p))
                    })
                    .when(form.previewing, |el| {
                        el.child(self.provider_draft_preview(form, p))
                    })
                    .child(footer),
            )
    }
}
