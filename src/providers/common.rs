use super::{Line, Tool, Workspace};
use crate::{
    editor::provider::{decode, encode},
    style::*,
};
use gpui::{ClipboardItem, Div, Keystroke, prelude::*, px, rgb};

pub(super) struct Draft {
    tool: Tool,
    line: Line,
    original: String,
    error: Option<String>,
    validated: bool,
    discard: bool,
}

impl Draft {
    fn new(tool: Tool, raw: &str) -> Self {
        let original = encode(raw);
        Self {
            tool,
            line: Line::from_text(original.clone()),
            original,
            error: None,
            validated: false,
            discard: false,
        }
    }

    fn dirty(&self) -> bool {
        self.line.query != self.original
    }

    pub(super) fn insert(&mut self, text: &str) {
        if self.discard {
            return;
        }
        let encoded = encode(text);
        let retained = if self.line.all {
            0
        } else {
            self.line.query.len()
        };
        self.validated = false;
        if encoded.len().saturating_add(retained) > 131072 || encoded.chars().any(char::is_control)
        {
            self.error =
                Some("输入过长或包含控制字符 / Oversized input or control characters".into());
            return;
        }
        self.line.insert(&encoded, 131072);
        self.error = None;
    }
}

impl Workspace {
    pub(crate) fn can_leave_provider_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if self.in_catalog()
            && let Some(draft) = &mut self.catalog.common
            && draft.dirty()
        {
            draft.discard = true;
            self.preedit.clear();
            self.cursor = None;
            cx.notify();
            return false;
        }
        true
    }

    fn toggle_common(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if !self.can_leave_provider_editor(cx) {
            return;
        }
        let expand = self.catalog.common.is_none();
        self.reset_input();
        if expand {
            self.catalog.common = Some(Draft::new(tool, self.prefs.common(tool)));
        }
        cx.notify();
    }

    fn validate_common(&mut self, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() {
            return;
        }
        if let Some(draft) = &mut self.catalog.common {
            draft.error = self
                .prefs
                .check_common(draft.tool, &decode(&draft.line.query), None)
                .err();
            draft.validated = draft.error.is_none();
            cx.notify();
        }
    }

    fn save_common(&mut self, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() || !self.provider_writable(cx) {
            return;
        }
        let Some(draft) = &mut self.catalog.common else {
            return;
        };
        if draft.tool != self.provider_tool || draft.discard || !draft.dirty() {
            return;
        }
        if let Err(error) = self
            .prefs
            .update_common(draft.tool, decode(&draft.line.query))
        {
            draft.validated = false;
            draft.error = Some(error);
            cx.notify();
            return;
        }
        self.reset_input();
        self.save_provider_change(
            self.t(
                "已保存通用配置，仅用于新会话",
                "Common settings saved for new sessions",
            )
            .into(),
            cx,
        );
    }

    pub(super) fn common_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(draft) = &mut self.catalog.common else {
            return false;
        };
        let ctrl = key.modifiers.control;
        let name = key.key.as_str();
        if draft.discard {
            match name {
                "escape" => draft.discard = false,
                "enter" => self.reset_input(),
                _ => return true,
            }
            cx.notify();
            return true;
        }
        match name {
            "escape" => self.toggle_common(self.provider_tool, cx),
            "enter" if ctrl => self.validate_common(cx),
            "enter" => draft.insert("\n"),
            "a" if ctrl => draft.line.all = true,
            "v" if ctrl => self.paste(cx),
            "s" if ctrl => self.save_common(cx),
            "c" if ctrl && draft.line.all => {
                cx.write_to_clipboard(ClipboardItem::new_string(decode(&draft.line.query)))
            }
            "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                draft.line.edit(name);
                if matches!(name, "backspace" | "delete") {
                    draft.validated = false;
                    draft.error = None;
                }
            }
            _ => return ctrl || key.modifiers.alt,
        }
        cx.notify();
        true
    }

    pub(super) fn common_panel(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        let draft = self.catalog.common.as_ref();
        let dirty = draft.is_some_and(Draft::dirty);
        let codex = tool == Tool::Codex;
        let save_label = if dirty {
            self.t("保存", "Save")
        } else if self.prefs.common(tool).trim().is_empty() {
            self.t("未设置", "Not set")
        } else {
            self.t("已设置", "Configured")
        };
        let title = row()
            .id("provider-common")
            .cursor_pointer()
            .gap(px(8.))
            .h(px(32.))
            .flex_1()
            .min_w_0()
            .child(icon(
                if draft.is_some() {
                    "M6 15l6-6 6 6"
                } else {
                    "M6 9l6 6 6-6"
                },
                16.,
                p.muted,
            ))
            .child(
                text(
                    format!("{} {}", tool.label(), self.t("通用配置", "common settings")),
                    14.,
                    p.text,
                )
                .min_w_0()
                .truncate()
                .font_weight(gpui::FontWeight::SEMIBOLD),
            )
            .child(p.badge(if codex { "TOML" } else { "JSON" }))
            .on_click(cx.listener(move |ui, _, window, cx| {
                window.focus(&ui.focus, cx);
                ui.toggle_common(tool, cx)
            }));
        let header = row()
            .flex_none()
            .gap(px(8.))
            .child(title)
            .when(draft.is_none(), |el| {
                el.child(text(save_label, 12., p.muted).flex_none()).child(
                    p.icon_button("edit-common", PEN)
                        .tooltip(p.tip(self.t("编辑通用配置", "Edit common settings")))
                        .on_click(cx.listener(move |ui, _, window, cx| {
                            window.focus(&ui.focus, cx);
                            ui.toggle_common(tool, cx);
                        })),
                )
            })
            .when_some(draft, |el, draft| {
                if draft.discard {
                    return el
                        .child(text(self.t("放弃更改？", "Discard edits?"), 13., p.accent))
                        .child(
                            p.button("continue-common", self.t("继续编辑", "Keep editing"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(d) = &mut ui.catalog.common {
                                        d.discard = false;
                                    }
                                    cx.notify();
                                })),
                        )
                        .child(
                            p.button("discard-common", self.t("放弃", "Discard"))
                                .text_color(rgb(p.red))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.reset_input();
                                    cx.notify();
                                })),
                        );
                }
                el.child(
                    p.button("validate-common", self.t("校验", "Validate"))
                        .tooltip(p.tip(self.t(
                            "检查配置与供应商依赖  Ctrl+Enter",
                            "Validate settings and dependencies  Ctrl+Enter",
                        )))
                        .on_click(cx.listener(|ui, _, _, cx| ui.validate_common(cx))),
                )
                .child(
                    p.primary("save-common")
                        .h(px(32.))
                        .px(px(12.))
                        .text_size(px(13.))
                        .child(icon(CHECK, 14., p.on_primary))
                        .child(save_label)
                        .when(!dirty, |el| el.opacity(0.45).cursor_default())
                        .when(dirty, |el| {
                            el.tooltip(p.tip(
                                self.t("保存通用配置  Ctrl+S", "Save common settings  Ctrl+S"),
                            ))
                            .on_click(cx.listener(|ui, _, _, cx| ui.save_common(cx)))
                        }),
                )
            });
        let panel = col()
            .gap(px(9.))
            .min_w_0()
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .px(px(12.))
            .py(px(9.))
            .child(header);
        let Some(draft) = draft else {
            return panel.flex_none();
        };
        let example = if codex {
            r#"model_reasoning_effort = "high""#
        } else {
            r#"{"alwaysThinkingEnabled":true}"#
        };
        let linked = self
            .prefs
            .providers
            .iter()
            .filter(|item| item.tool == tool && item.managed.as_ref().is_some_and(|m| m.use_common))
            .count();
        let info = self.t("专属配置优先。可粘贴多行，清空后保存即移除，请勿填写凭据。",
            "Provider settings override these. Paste multiple lines or save empty to clear. No credentials.");
        panel
            .flex_1()
            .min_h_0()
            .child(text(
                format!(
                    "{} {linked}  ·  {info}",
                    self.t("关联供应商", "Linked providers:")
                ),
                12.,
                p.muted,
            ))
            .when(!draft.discard, |el| {
                el.child(
                    row()
                        .flex_none()
                        .child(self.line_field(&draft.line, example, p, cx)),
                )
            })
            .when_some(draft.error.clone(), |el, error| {
                el.child(text(error, 13., p.red))
            })
            .when(draft.validated, |el| {
                el.child(text(
                    self.t("校验通过，尚未写入", "Valid. No changes written."),
                    12.,
                    p.green,
                ))
            })
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .id("common-preview")
                    .overflow_y_scroll()
                    .rounded_md()
                    .p(px(12.))
                    .bg(rgb(p.bg))
                    .gap(px(8.))
                    .child(text(
                        if draft.line.query.is_empty() {
                            self.t("示例 · 尚未输入", "Example · No input yet")
                        } else {
                            self.t("配置预览", "Configuration preview")
                        },
                        12.,
                        p.muted,
                    ))
                    .child(
                        text(
                            if draft.line.query.is_empty() {
                                example.to_owned()
                            } else {
                                decode(&draft.line.query)
                            },
                            13.,
                            p.sub,
                        )
                        .font_family("Consolas")
                        .line_height(px(20.)),
                    ),
            )
    }
}

#[test]
fn editing_common_does_not_mark_normalized_newlines_dirty_or_apply_during_discard() {
    let mut draft = Draft::new(Tool::Codex, "model='gpt-5'\r\n");
    assert!(!draft.dirty());
    draft.insert("model='gpt-5'\n");
    assert!(!draft.dirty());
    draft.insert("model_reasoning_effort='high'");
    assert!(draft.dirty());
    draft.discard = true;
    draft.insert("ignored");
    assert_eq!(
        decode(&draft.line.query),
        "model='gpt-5'\nmodel_reasoning_effort='high'"
    );
}

#[test]
fn standalone_settings_validate_before_replacing_and_roundtrip() -> anyhow::Result<()> {
    let mut prefs = crate::model::Settings::default();
    let toml = "model_reasoning_effort='high'\n[tui]\nanimations=true";
    prefs.update_common(Tool::Codex, toml.into()).unwrap();
    assert!(
        prefs
            .update_common(Tool::Codex, "unsupported=1".into())
            .is_err()
    );
    assert!(prefs.update_common(Tool::Claude, toml.into()).is_err());
    assert!(prefs.common(Tool::Claude).is_empty());
    let loaded = crate::model::Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
    assert_eq!(loaded.common(Tool::Codex), toml);
    Ok(())
}
