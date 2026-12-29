use super::{Details, Line, Provider, Workspace, details::card};
use crate::{
    editor::provider::KeyInput,
    model::Language,
    provider::{KeyAction, ProviderKey},
    style::*,
};
use gpui::{
    Div, FontWeight, Keystroke, MouseButton, MouseDownEvent, Pixels, Point, div, prelude::*, px,
    rgb,
};

const UP: &str = "ChevronUp";
const KEY: &str = "KeyRound";

#[derive(Default)]
pub(super) struct Dialog {
    id: Option<u64>,
    label: Line,
    secret: KeyInput,
    typing_key: bool,
    deleting: bool,
    replacement: Option<u64>,
    error: Option<String>,
}

impl Dialog {
    pub(super) fn insert(&mut self, text: &str, lang: Language) {
        if self.deleting {
            return;
        }
        self.error = None;
        if self.typing_key {
            if !self.secret.insert(text) {
                self.error = Some(
                    lang.t(
                        "请使用不含空格的可打印英文字符，最多 8192 字节",
                        "Enter up to 8192 printable ASCII characters without spaces",
                    )
                    .into(),
                );
            }
        } else {
            self.label.insert(text, 48);
        }
    }
    fn action(&self) -> KeyAction<'_> {
        if self.deleting
            && let Some(id) = self.id
        {
            KeyAction::Delete {
                id,
                replacement: self.replacement,
            }
        } else {
            KeyAction::Save {
                id: self.id,
                label: &self.label.query,
                secret: &self.secret.value,
            }
        }
    }
}

impl Workspace {
    pub(super) fn edit_api_key(&mut self, entry: Option<(u64, String)>, cx: &mut Context<Self>) {
        self.catalog.key_dialog = Some(Dialog {
            id: entry.as_ref().map(|e| e.0),
            label: Line::from_text(entry.map(|e| e.1).unwrap_or_default()),
            ..Default::default()
        });
        self.preedit.clear();
        cx.notify();
    }

    fn close_key_dialog(&mut self, cx: &mut Context<Self>) {
        self.catalog.key_dialog = None;
        self.preedit.clear();
        self.cursor = None;
        cx.notify();
    }

    fn apply_key_change(&mut self, action: Option<KeyAction<'_>>, cx: &mut Context<Self>) {
        let Some((id, Details::Keys)) = self.catalog.detail else {
            return;
        };
        if !self.preedit.is_empty() || !self.provider_writable(cx) {
            return;
        }
        let Some(action) = action.or_else(|| self.catalog.key_dialog.as_ref().map(Dialog::action))
        else {
            return;
        };
        if let Err(error) = self.prefs.change_key(id, action) {
            if let Some(dialog) = &mut self.catalog.key_dialog {
                dialog.error = Some(error);
                cx.notify();
            } else {
                self.show(error, cx);
            }
            return;
        }
        self.close_key_dialog(cx);
        self.save_provider_change(
            self.t("密钥已保存，仅影响新会话", "Keys saved for new sessions")
                .into(),
            cx,
        );
    }

    pub(super) fn key_dialog_input(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(d) = &mut self.catalog.key_dialog else {
            return false;
        };
        let ctrl = key.modifiers.control;
        match key.key.as_str() {
            "escape" => self.close_key_dialog(cx),
            _ if d.deleting => return true,
            "tab" => d.typing_key = !d.typing_key,
            "enter" if !d.typing_key && !ctrl => d.typing_key = true,
            "enter" => self.apply_key_change(None, cx),
            "s" if ctrl => self.apply_key_change(None, cx),
            "a" if ctrl => {
                if d.typing_key {
                    d.secret.select_all();
                } else {
                    d.label.select_all();
                }
            }
            "c" if ctrl && !d.typing_key && d.label.selected() => cx.write_to_clipboard(
                gpui::ClipboardItem::new_string(d.label.selected_text().to_owned()),
            ),
            "v" if ctrl => self.paste(cx),
            name @ ("left" | "right" | "home" | "end" | "backspace" | "delete") => {
                d.error = None;
                if d.typing_key {
                    d.secret.edit(name);
                } else {
                    d.label.edit(name);
                }
            }
            _ => return ctrl,
        }
        cx.notify();
        true
    }

    fn key_form(&self, d: &Dialog, p: Theme, cx: &Context<Self>) -> Div {
        let label_hint = self.t("名称，如「开发环境」", "Label, e.g. Development");
        let secret_hint = if d.id.is_some() {
            self.t(
                "留空保留原密钥，输入新值替换",
                "Leave blank to keep the saved key",
            )
        } else {
            self.t("输入 API 密钥", "Enter API key")
        };
        let label = if d.typing_key {
            row()
                .flex_1()
                .h(px(36.))
                .rounded_md()
                .px(px(10.))
                .border_1()
                .border_color(rgb(p.line))
                .bg(rgb(p.bg))
                .child(if d.label.query.is_empty() {
                    text(label_hint, 13., p.muted)
                } else {
                    text(&d.label.query, 13., p.text).truncate()
                })
        } else {
            self.line_field(&d.label, label_hint, p, cx).h(px(36.))
        };
        col()
            .gap(px(10.))
            .child(
                text(
                    if d.id.is_some() {
                        self.t("编辑密钥", "Edit key")
                    } else {
                        self.t("新增密钥", "Add key")
                    },
                    16.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(
                self.t(
                    "名称公开显示，请勿填写密钥。密钥单独加密保存，不支持查看明文。",
                    "Use a public label. Secrets are encrypted separately and cannot be displayed.",
                ),
                12.,
                p.muted,
            ))
            .child(
                row()
                    .h(px(36.))
                    .id("key-label")
                    .cursor_text()
                    .child(text(self.t("名称", "Label"), 13., p.sub).w(px(85.)))
                    .child(label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                            ui.focus_key_input(false, e.position, cx)
                        }),
                    ),
            )
            .child(
                row()
                    .h(px(36.))
                    .id("key-secret")
                    .cursor_text()
                    .child(text(self.t("API 密钥", "API key"), 13., p.sub).w(px(85.)))
                    .child(self.secret_input(&d.secret, d.typing_key, secret_hint, p, cx))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                            ui.focus_key_input(true, e.position, cx)
                        }),
                    ),
            )
    }

    fn focus_key_input(&mut self, secret: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.catalog.key_dialog
            && d.typing_key != secret
        {
            d.typing_key = secret;
            if secret {
                d.secret.press(at);
            } else {
                d.label.press(at);
            }
            self.preedit.clear();
            cx.notify();
        }
    }

    fn key_delete(&self, d: &Dialog, keys: &[ProviderKey], p: Theme, cx: &Context<Self>) -> Div {
        let Some(entry) = keys.iter().find(|k| Some(k.id) == d.id) else {
            return col();
        };
        let choose = entry.active && keys.len() > 1;
        let mut result = col()
            .gap(px(10.))
            .child(
                text(
                    format!(
                        "{}「{}」?",
                        self.t("确认删除密钥", "Remove key "),
                        entry.label
                    ),
                    16.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(text(
                self.t(
                    "删除后无法撤销，不会停止运行中的会话。",
                    "This cannot be undone. Existing sessions will keep running.",
                ),
                13.,
                p.sub,
            ));
        if choose {
            let hint = self.t(
                "请选择替代密钥。若无可选项，请返回并启用其他密钥。",
                "Select a replacement. If none are available, go back and enable another key.",
            );
            result = result.child(text(hint, 13., p.sub));
            for key in keys.iter().filter(|k| k.enabled && !k.active) {
                let id = key.id;
                let selected = d.replacement == Some(id);
                result = result.child(
                    p.button(("key-replacement", id), "")
                        .justify_start()
                        .when(selected, |el| {
                            el.border_color(rgb(p.accent))
                                .child(icon(CHECK, 14., p.accent))
                        })
                        .child(key.label.clone())
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if let Some(d) = &mut ui.catalog.key_dialog {
                                d.replacement = Some(id);
                                d.error = None;
                                cx.notify();
                            }
                        })),
                );
            }
        }
        result
    }

    pub(super) fn provider_keys(&self, item: &Provider, p: Theme, cx: &Context<Self>) -> Div {
        let Some(m) = item.managed.as_ref() else {
            return col();
        };
        if let Some(d) = &self.catalog.key_dialog {
            let blocked = d.deleting && m.keys.len() == 1 && self.prefs.provider_in_use(item.id);
            let needs_choice = d.deleting
                && m.keys.len() > 1
                && m.active_key().map(|k| k.id) == d.id
                && d.replacement.is_none();
            let allow = !blocked && !needs_choice;
            return card(p)
                .when(blocked, |el| {
                    el.child(text(
                        self.t(
                            "请先解除项目绑定或工作区默认。",
                            "Clear project and workspace defaults first.",
                        ),
                        13.,
                        p.red,
                    ))
                })
                .child(if d.deleting {
                    self.key_delete(d, &m.keys, p, cx)
                } else {
                    self.key_form(d, p, cx)
                })
                .when_some(d.error.as_ref(), |el, e| el.child(text(e, 13., p.red)))
                .child(
                    row()
                        .gap(px(8.))
                        .justify_end()
                        .child(
                            p.button("key-cancel", self.t("取消  Esc", "Cancel  Esc"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.close_key_dialog(cx))),
                        )
                        .child(
                            p.primary("key-submit")
                                .h(px(32.))
                                .text_size(px(13.))
                                .when(d.deleting, |el| el.bg(rgb(p.red)))
                                .child(if d.deleting {
                                    self.t("确认删除", "Remove key")
                                } else {
                                    self.t("保存  Ctrl+S", "Save  Ctrl+S")
                                })
                                .when(!allow, |el| el.opacity(0.5).cursor_default())
                                .when(allow, |el| {
                                    el.on_click(
                                        cx.listener(|ui, _, _, cx| ui.apply_key_change(None, cx)),
                                    )
                                }),
                        ),
                );
        }
        let count = m.keys.len();
        let heading = row()
            .gap(px(10.))
            .child(p.home(KEY, 18., p.accent))
            .child(
                text(self.t("API 密钥", "API keys"), 16., p.text).font_weight(FontWeight::SEMIBOLD),
            )
            .child(p.badge(format!("{count} / 32")))
            .child(div().flex_1())
            .child(
                p.primary("add-api-key")
                    .h(px(32.))
                    .text_size(px(13.))
                    .child(icon(ADD, 15., p.on_primary))
                    .child(self.t("新增密钥", "Add key"))
                    .tooltip(p.tip("Ctrl+N"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.edit_api_key(None, cx))),
            );
        let description = self.t(
            "仅当前密钥用于获取模型和新会话。排序不切换密钥，已运行的会话不受影响。",
            "Only the active key is used for model discovery and new sessions. Reordering does not switch keys.",
        );
        let content = card(p).child(heading).child(text(description, 13., p.sub));
        if count == 0 {
            let hint = if m.base_url.is_empty() {
                self.t(
                    "请先在基本信息中编辑并保存 API 地址。",
                    "First save an API URL in Basic info.",
                )
            } else {
                self.t(
                    "暂无密钥，添加的第一条将自动激活。",
                    "No keys yet. Your first key will be activated automatically.",
                )
            };
            return content.child(
                row()
                    .h(px(92.))
                    .justify_center()
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .child(text(hint, 13., p.muted)),
            );
        }
        content.children(
            m.keys
                .iter()
                .enumerate()
                .map(|(index, entry)| self.api_key_row(entry, index, count, p, cx)),
        )
    }

    fn api_key_row(
        &self,
        entry: &ProviderKey,
        index: usize,
        count: usize,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let id = entry.id;
        let enabled = entry.enabled;
        let label = entry.label.clone();
        let status = if entry.active {
            self.t("当前", "Active")
        } else if enabled {
            self.t("已启用", "Enabled")
        } else {
            self.t("已禁用", "Disabled")
        };
        let mut line = row()
            .h(px(54.))
            .flex_none()
            .gap(px(8.))
            .px(px(12.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(if entry.active { p.accent } else { p.line }))
            .bg(rgb(if entry.active { p.active } else { p.panel }))
            .child(dot(if entry.active { p.green } else { p.muted }))
            .child(
                text(&label, 14., if enabled { p.text } else { p.muted })
                    .truncate()
                    .min_w_0()
                    .id(("key-name", id))
                    .tooltip(p.tip(label.clone())),
            )
            .child(p.badge(status).when(entry.active, |el| {
                el.text_color(rgb(p.green)).bg(rgb(p.panel))
            }))
            .child(div().flex_1());
        if !entry.active {
            if enabled {
                line = line.child(
                    p.button(("key-activate", id), self.t("设为当前", "Activate"))
                        .h(px(28.))
                        .text_color(rgb(p.accent))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.apply_key_change(Some(KeyAction::Activate(id)), cx)
                        })),
                );
            }
            let toggle = if enabled {
                self.t("禁用", "Disable")
            } else {
                self.t("启用", "Enable")
            };
            line = line.child(p.button(("key-enable", id), toggle).h(px(28.)).on_click(
                cx.listener(move |ui, _, _, cx| {
                    ui.apply_key_change(Some(KeyAction::Enable(id, !enabled)), cx)
                }),
            ));
        }
        for (offset, path, tip, can_move) in [
            (-1, UP, self.t("上移", "Move up"), index > 0),
            (1, DOWN, self.t("下移", "Move down"), index + 1 < count),
        ] {
            let name = if offset < 0 { "key-up" } else { "key-down" };
            line = line.child(
                p.icon_button((name, id), path)
                    .tooltip(p.tip(tip))
                    .when(!can_move, |el| el.opacity(0.25).cursor_default())
                    .when(can_move, |el| {
                        el.on_click(cx.listener(move |ui, _, _, cx| {
                            ui.apply_key_change(Some(KeyAction::Move(id, offset)), cx)
                        }))
                    }),
            );
        }
        line.child(
            p.icon_button(("key-edit", id), PEN)
                .tooltip(p.tip(self.t("编辑", "Edit")))
                .on_click(
                    cx.listener(move |ui, _, _, cx| ui.edit_api_key(Some((id, label.clone())), cx)),
                ),
        )
        .child(
            p.icon_button(("key-remove", id), TRASH)
                .tooltip(p.tip(self.t("删除", "Remove")))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    ui.catalog.key_dialog = Some(Dialog {
                        id: Some(id),
                        deleting: true,
                        ..Default::default()
                    });
                    cx.notify();
                })),
        )
    }
}
