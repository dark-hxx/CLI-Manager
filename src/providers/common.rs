use super::{Tool, Workspace};
use crate::{
    editor::provider::code::{Code, Slot},
    style::*,
};
use gpui::{Div, Keystroke, prelude::*, px, rgb};

pub(super) struct Draft {
    tool: Tool,
    pub(super) code: Code,
    error: Option<String>,
    validated: bool,
    discard: bool,
}

impl Draft {
    fn new(tool: Tool, raw: &str) -> Self {
        let mut code = Code::new(raw);
        code.buffer.select_all();
        Self {
            tool,
            code,
            error: None,
            validated: false,
            discard: false,
        }
    }

    fn dirty(&self) -> bool {
        self.code.buffer.dirty()
    }

    pub(super) fn insert(&mut self, text: &str) {
        if self.discard {
            return;
        }
        self.validated = false;
        self.code.insert(text);
        self.error = None;
    }
}

impl Workspace {
    pub(crate) fn can_leave_provider_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.leave_document(super::documents::Leave::Close, cx) {
            return false;
        }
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
        if let Some(draft) = &mut self.catalog.common
            && !draft.code.error
        {
            draft.error = self
                .prefs
                .check_common(draft.tool, draft.code.raw(), None)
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
        if draft.tool != self.provider_tool || draft.discard || draft.code.error || !draft.dirty() {
            return;
        }
        if let Err(error) = self
            .prefs
            .update_common(draft.tool, draft.code.raw().to_owned())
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
            "s" if ctrl => self.save_common(cx),
            _ if draft.code.key(key, cx) => {
                draft.validated = false;
                draft.error = None;
            }
            _ => return ctrl || key.modifiers.alt,
        }
        cx.notify();
        true
    }

    pub(super) fn common_panel(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        let draft = self.catalog.common.as_ref();
        let dirty = draft.is_some_and(Draft::dirty);
        let can_save = draft.is_some_and(|d| dirty && !d.code.error);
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
                        .when(!can_save, |el| el.opacity(0.45).cursor_default())
                        .when(can_save, |el| {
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
        let linked = self
            .prefs
            .providers
            .iter()
            .filter(|item| item.tool == tool && item.managed.as_ref().is_some_and(|m| m.use_common))
            .count();
        let info = self.t("专属配置优先，清空保存即移除。只用可信配置，勿填凭据；CLI 可能执行命令。",
            "Provider overrides win. Clear to remove. Trusted settings only: CLI may run commands. No secrets.");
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
                el.child(self.code_box(Slot::Common, &draft.code, true, 222., p, cx))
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
        draft.code.raw().to_owned(),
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
            .update_common(Tool::Codex, "broken = [".into())
            .is_err()
    );
    assert!(prefs.update_common(Tool::Claude, toml.into()).is_err());
    assert!(prefs.common(Tool::Claude).is_empty());
    let loaded = crate::model::Settings::from_bytes(&serde_json::to_vec(&prefs)?)?;
    assert_eq!(loaded.common(Tool::Codex), toml);
    Ok(())
}
