use super::{Catalog, Surface, Tool, Workspace};
use crate::{
    editor::provider::code::{Code, Slot},
    model::{Language, Settings},
    style::*,
};
use gpui::{Div, Keystroke, div, prelude::*, px, rgb};

pub(super) struct Draft {
    tool: Tool,
    pub(super) code: Code,
    opened: bool,
    pub(super) focused: bool,
    error: Option<String>,
    invalid_input: bool,
    validated: bool,
    discard: bool,
    pub(super) pending: Option<String>,
}

impl Draft {
    fn new(tool: Tool, raw: &str) -> Self {
        Self {
            tool,
            code: Code::new(raw),
            opened: true,
            focused: true,
            error: None,
            invalid_input: false,
            validated: false,
            discard: false,
            pending: None,
        }
    }

    pub(super) fn dirty(&self) -> bool {
        self.code.buffer.dirty()
    }

    fn toggle(&mut self) {
        self.opened = !self.opened;
        self.focused = self.opened;
    }

    fn changed(&mut self, lang: Language) {
        self.validated = false;
        self.error = None;
        let raw = self.code.raw();
        if raw.trim().is_empty() {
            self.error = Some(
                lang.t("通用配置不能为空", "Common settings cannot be empty")
                    .into(),
            );
        } else if self.tool == Tool::Claude {
            self.error = match serde_json::from_str::<serde_json::Value>(raw) {
                Ok(serde_json::Value::Object(_)) => None,
                Ok(_) => Some(
                    lang.t("JSON 顶层必须是对象", "Expected a JSON object")
                        .into(),
                ),
                Err(e) => Some(format!(
                    "JSON · {} {}:{}",
                    lang.t("请检查行列", "Check line and column"),
                    e.line(),
                    e.column()
                )),
            };
        }
        self.invalid_input = self.error.is_some();
    }

    fn can_validate(&self) -> bool {
        !self.discard
            && self.pending.is_none()
            && !self.code.error
            && !self.invalid_input
            && !self.code.raw().trim().is_empty()
    }

    pub(super) fn insert(&mut self, text: &str, lang: Language) {
        if self.discard || self.pending.is_some() || !self.opened {
            return;
        }
        self.code.insert(text);
        self.changed(lang);
    }

    fn check(&mut self, prefs: &Settings) -> bool {
        self.changed(prefs.lang);
        if self.error.is_none() && !self.code.error {
            self.error = prefs.check_common(self.tool, self.code.raw(), None).err();
            self.validated = self.error.is_none();
        }
        self.validated
    }

    fn start_save(&mut self, prefs: &mut Settings) -> bool {
        if self.pending.is_some() || self.discard || !self.dirty() {
            return false;
        }
        if !self.check(prefs) {
            self.opened = true;
            return false;
        }
        self.pending = Some(prefs.common(self.tool).to_owned());
        prefs.assign_common(self.tool, self.code.raw().to_owned());
        true
    }

    fn finish(&mut self, prefs: &mut Settings, ok: bool) {
        let Some(previous) = self.pending.take() else {
            return;
        };
        if ok {
            self.code.buffer.mark_saved();
            self.validated = true;
        } else {
            prefs.assign_common(self.tool, previous);
            self.error = Some(
                prefs
                    .lang
                    .t(
                        "保存失败，草稿已保留，请重试",
                        "Save failed. Your draft is preserved; retry.",
                    )
                    .into(),
            );
            self.validated = false;
        }
    }
}

impl Catalog {
    pub(super) fn common_input(&self) -> bool {
        self.surface == Surface::Catalog
            && !self.searching
            && !self.keyboard_focus
            && self.detail.is_none()
            && self.menu.is_none()
            && self.common.as_ref().is_some_and(|d| d.opened && d.focused)
    }

    pub(crate) fn activate_common(&mut self) {
        self.searching = false;
        self.keyboard_focus = false;
        if let Some(d) = &mut self.common {
            d.focused = true;
        }
    }
}

impl Workspace {
    pub(crate) fn prepare_common(&mut self, width: f32) {
        if let Some(d) = self.catalog.common.as_mut().filter(|d| d.opened) {
            let padding = if width < 800. { 28. } else { 72. };
            d.code
                .wrap_config(width - padding - 28., d.tool == Tool::Codex);
        }
    }

    pub(crate) fn can_leave_provider_editor(&mut self, cx: &mut Context<Self>) -> bool {
        if self.catalog.access.dialog.is_some() {
            self.close_access(cx);
            return false;
        }
        if !self.leave_document(super::documents::Leave::Close, cx) {
            return false;
        }
        if self.in_catalog()
            && let Some(draft) = &mut self.catalog.common
        {
            if draft.pending.is_some() {
                return false;
            }
            if draft.dirty() {
                draft.discard = true;
                draft.opened = true;
                self.catalog.activate_common();
                self.preedit.clear();
                self.cursor = None;
                cx.notify();
                return false;
            }
            self.catalog.common = None;
        }
        true
    }

    fn toggle_common(&mut self, tool: Tool, cx: &mut Context<Self>) {
        self.reset_input();
        if let Some(d) = &mut self.catalog.common {
            if !d.discard {
                d.toggle();
            }
        } else {
            self.catalog.common = Some(Draft::new(tool, self.prefs.common(tool)));
        }
        cx.notify();
    }

    // 通用配置的来源是工作区最后保存的文档，不是 CLI Home 的全局配置。
    fn reload_common(&mut self, confirmed: bool, cx: &mut Context<Self>) {
        if !self.preedit.is_empty() {
            return;
        }
        let tool = self.provider_tool;
        if let Some(d) = &mut self.catalog.common {
            if d.pending.is_some() || d.tool != tool {
                return;
            }
            if d.dirty() && !confirmed {
                d.discard = true;
                d.opened = true;
                self.catalog.activate_common();
                self.cursor = None;
                cx.notify();
                return;
            }
        }
        let mut fresh = Draft::new(tool, self.prefs.common(tool));
        fresh.opened = self.catalog.common.as_ref().is_some_and(|d| d.opened);
        fresh.focused = fresh.opened;
        self.catalog.common = Some(fresh);
        self.cursor = None;
        self.show(
            self.t(
                "已重新载入工作区通用配置",
                "Workspace common settings reloaded",
            ),
            cx,
        );
    }

    fn validate_common(&mut self, cx: &mut Context<Self>) {
        if self.preedit.is_empty()
            && let Some(draft) = &mut self.catalog.common
            && !draft.discard
            && draft.pending.is_none()
        {
            draft.check(&self.prefs);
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
        if draft.tool != self.provider_tool || !draft.start_save(&mut self.prefs) {
            cx.notify();
            return;
        }
        self.save_provider_change(
            self.t(
                "已保存通用配置，仅用于新会话",
                "Common settings saved for new sessions",
            )
            .into(),
            cx,
        );
    }

    pub(super) fn finish_common_save(&mut self, ok: bool) {
        if let Some(draft) = &mut self.catalog.common {
            draft.finish(&mut self.prefs, ok);
        }
    }

    pub(super) fn common_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(draft) = &mut self.catalog.common else {
            return false;
        };
        let ctrl = key.modifiers.control || key.modifiers.platform;
        let name = key.key.as_str();
        if draft.pending.is_some() {
            return true;
        }
        if draft.discard {
            if name == "escape" {
                draft.discard = false;
            }
            cx.notify();
            return true;
        }
        match name {
            "escape" => self.toggle_common(self.provider_tool, cx),
            "enter" if ctrl => self.validate_common(cx),
            "s" if ctrl => self.save_common(cx),
            "tab" if !ctrl && !key.modifiers.shift => draft.insert("  ", self.prefs.lang),
            _ if draft.code.key(key, cx) => {
                if matches!(
                    name,
                    "delete" | "backspace" | "enter" | "v" | "x" | "z" | "y"
                ) {
                    draft.changed(self.prefs.lang);
                }
            }
            _ => return ctrl || key.modifiers.alt,
        }
        cx.notify();
        true
    }

    pub(super) fn common_panel(
        &self,
        tool: Tool,
        height: f32,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let draft = self.catalog.common.as_ref().filter(|d| d.tool == tool);
        let dirty = draft.is_some_and(Draft::dirty);
        let pending = draft.is_some_and(|d| d.pending.is_some());
        let opened = draft.is_some_and(|d| d.opened);
        let can_save = dirty && draft.is_some_and(Draft::can_validate);
        let empty = self.prefs.common(tool).trim().is_empty();
        let codex = tool == Tool::Codex;
        let label = if pending {
            self.t("保存中…", "Saving…")
        } else if dirty {
            self.t("保存", "Save")
        } else if empty {
            self.t("未设置", "Not set")
        } else {
            self.t("已保存", "Saved")
        };
        let title = row()
            .id("provider-common")
            .cursor_pointer()
            .gap(px(8.))
            .h(px(30.))
            .flex_1()
            .min_w_0()
            .child(icon(
                if opened { "ChevronUp" } else { "ChevronDown" },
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
                ui.toggle_common(tool, cx);
            }));
        let header = row()
            .flex_none()
            .gap(px(5.))
            .child(title)
            .child(
                p.icon_button("refresh-common", REFRESH)
                    .tooltip(p.tip(self.t(
                        "重新载入工作区已保存的通用配置",
                        "Reload saved common settings from this workspace",
                    )))
                    .when(!pending, |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| ui.reload_common(false, cx)))
                    }),
            )
            .child(
                p.primary("save-common")
                    .h(px(28.))
                    .px(px(10.))
                    .text_size(px(12.))
                    .child(icon(
                        if dirty || empty { "Save" } else { CHECK },
                        14.,
                        p.on_primary,
                    ))
                    .child(label)
                    .when(!can_save, |el| el.opacity(0.48).cursor_default())
                    .when(can_save, |el| {
                        el.tooltip(
                            p.tip(self.t("保存通用配置  Ctrl+S", "Save common settings  Ctrl+S")),
                        )
                        .on_click(cx.listener(|ui, _, _, cx| ui.save_common(cx)))
                    }),
            );
        let panel = col()
            .gap(px(8.))
            .min_w_0()
            .flex_none()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .px(px(12.))
            .py(px(9.))
            .child(header);
        let Some(d) = draft else {
            return panel;
        };
        if d.discard {
            return panel.child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(text(
                        self.t("放弃未保存的更改？", "Discard unsaved edits?"),
                        13.,
                        p.accent,
                    ))
                    .child(
                        p.button("continue-common", self.t("继续编辑", "Keep editing"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if let Some(d) = &mut ui.catalog.common {
                                    d.discard = false;
                                }
                                ui.catalog.activate_common();
                                cx.notify();
                            })),
                    )
                    .child(
                        p.button("discard-common", self.t("放弃更改", "Discard edits"))
                            .text_color(rgb(p.red))
                            .on_click(cx.listener(|ui, _, _, cx| ui.reload_common(true, cx))),
                    ),
            );
        }
        let panel = panel.when_some(d.error.clone(), |el, error| {
            el.child(
                row()
                    .gap(px(6.))
                    .child(text(error, 12., p.red).flex_1().min_w_0())
                    .when(!d.invalid_input, |el| {
                        el.child(
                            p.icon_button("clear-common-error", CROSS)
                                .tooltip(p.tip(self.t("关闭提示", "Dismiss")))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(d) = &mut ui.catalog.common {
                                        d.error = None;
                                    }
                                    cx.notify();
                                })),
                        )
                    }),
            )
        });
        if !d.opened {
            return panel;
        }
        let linked = self
            .prefs
            .providers
            .iter()
            .filter(|item| item.tool == tool && item.managed.as_ref().is_some_and(|m| m.use_common))
            .count();
        let info = self.t(
            "仅启用通用配置的供应商继承这里的设置。",
            "Only opted-in providers inherit these settings.",
        );
        let hint = if codex {
            self.t(
                "TOML · 保存前可校验语法与依赖",
                "TOML · Check syntax and dependencies before saving",
            )
        } else {
            self.t("JSON · 顶层须为对象", "JSON · An object is required")
        };
        let active = self.catalog.common_input() && self.editor.is_none() && !pending;
        let validate = p
            .button("validate-common", self.t("校验", "Validate"))
            .h(px(27.))
            .text_color(rgb(p.accent))
            .tooltip(p.tip(self.t(
                "检查语法与供应商依赖  Ctrl+Enter",
                "Validate syntax and dependencies  Ctrl+Enter",
            )))
            .when(!d.can_validate(), |el| el.opacity(0.48).cursor_default())
            .when(d.can_validate(), |el| {
                el.on_click(cx.listener(|ui, _, _, cx| ui.validate_common(cx)))
            });
        let footer = row()
            .flex_none()
            .gap(px(8.))
            .min_w_0()
            .child(text(hint, 12., p.muted).min_w_0().truncate())
            .child(div().flex_1())
            .when(d.validated && !pending, |el| {
                el.child(icon(CHECK, 14., p.green)).child(text(
                    self.t("校验通过", "Valid"),
                    12.,
                    p.green,
                ))
            })
            .child(validate);
        let height = (height - 510.).clamp(110., 260.);
        let count = self.t("个关联供应商", "linked providers");
        let priority = self.t(
            "同名字段以供应商自身配置为准。仅使用可信配置，密钥请在供应商中管理。",
            "Provider values override shared fields. Use trusted settings only; manage secrets under API keys.",
        );
        panel
            .child(text(format!("{info} · {linked} {count}"), 12., p.sub))
            .child(self.code_box(Slot::Common, &d.code, active, height, p, cx))
            .child(footer)
            .child(text(priority, 12., p.muted))
    }
}

#[test]
fn catalog_focus_and_collapse_preserve_edits_without_intercepting_other_inputs() {
    let mut draft = Draft::new(Tool::Codex, "");
    draft.insert("model='sample'", Language::English);
    draft.toggle();
    draft.insert("ignored", Language::English);
    let mut catalog = Catalog {
        common: Some(draft),
        ..Default::default()
    };
    assert!(!catalog.common_input());
    catalog.common.as_mut().unwrap().toggle();
    assert!(catalog.common_input());
    catalog.searching = true;
    assert!(!catalog.common_input());
    catalog.activate_common();
    assert!(catalog.common_input());
    catalog.detail = Some((1, super::Details::Basic));
    assert!(!catalog.common_input());
    catalog.blur();
    assert!(!catalog.common_input());
    let draft = catalog.common.unwrap();
    assert!(draft.dirty());
    assert_eq!(draft.code.raw(), "model='sample'");
}

#[test]
fn save_waits_for_writer_and_failed_save_can_retry_without_losing_the_draft() {
    let mut prefs = Settings::default();
    let previous = "model='original'";
    let next = "model='changed'";
    prefs.update_common(Tool::Codex, previous.into()).unwrap();
    let mut draft = Draft::new(Tool::Codex, previous);
    draft.code.buffer.select_all();
    draft.insert(next, prefs.lang);
    assert!(draft.check(&prefs));
    assert_eq!(prefs.common(Tool::Codex), previous);
    draft.toggle();
    assert!(draft.start_save(&mut prefs));
    assert!(draft.dirty() && !draft.can_validate());
    assert!(!draft.start_save(&mut prefs));
    draft.finish(&mut prefs, false);
    assert_eq!(prefs.common(Tool::Codex), previous);
    assert_eq!(draft.code.raw(), next);
    assert!(draft.dirty() && draft.error.is_some() && draft.can_validate());
    assert!(draft.start_save(&mut prefs));
    draft.finish(&mut prefs, true);
    assert!(!draft.dirty() && draft.error.is_none() && draft.validated);
    assert_eq!(prefs.common(Tool::Codex), next);
    assert!(prefs.common(Tool::Claude).is_empty());
}

#[test]
fn common_editor_rejects_empty_non_object_and_sensitive_values() {
    let mut prefs = Settings::default();
    for (tool, raw, invalid_input) in [
        (Tool::Claude, "[]", true),
        (Tool::Claude, "{", true),
        (Tool::Codex, "   ", true),
        (Tool::Codex, "bad = [", false),
        (Tool::Codex, "[env]\napi_key='private-example'", false),
    ] {
        let mut draft = Draft::new(tool, "");
        assert!(!draft.can_validate());
        draft.insert(raw, prefs.lang);
        assert_eq!(draft.can_validate(), !invalid_input);
        assert!(!draft.start_save(&mut prefs));
        assert!(!draft.error.unwrap().contains("private-example"));
        assert!(prefs.common(tool).is_empty());
    }
}

#[test]
fn editing_common_does_not_mark_normalized_newlines_dirty_or_apply_during_discard() {
    let mut draft = Draft::new(Tool::Codex, "model='gpt-5'\r\n");
    assert!(!draft.dirty());
    draft.code.buffer.select_all();
    draft.insert("model='gpt-5'\n", Language::English);
    assert!(!draft.dirty());
    draft.insert("model_reasoning_effort='high'", Language::English);
    assert!(draft.dirty());
    draft.discard = true;
    draft.insert("ignored", Language::English);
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
