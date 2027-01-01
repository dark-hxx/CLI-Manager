//! This draft never replaces the active catalog until the host verifies and saves it.
use super::*;
use crate::plugins::{MarketSource, trust::fingerprint};
use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::{MouseButton, MouseDownEvent};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Picker {
    Market,
    Signer,
}

pub(super) struct SourceDialog {
    official: String,
    custom: bool,
    repository: Line,
    key: Option<String>,
    pub(super) editing: bool,
    menu: Option<(Picker, usize)>,
    result: Option<Result<usize, String>>,
}

impl SourceDialog {
    fn new(current: &MarketSource) -> Self {
        let official = MarketSource::official().map(|s| s.repository);
        let error = official.as_ref().err().filter(|_| !current.custom);
        Self {
            custom: current.custom,
            key: current.key.clone(),
            repository: Line::from_text(if current.custom {
                current.repository.clone()
            } else {
                String::new()
            }),
            editing: false,
            menu: None,
            result: error.map(|e| Err(e.to_string())),
            official: official.unwrap_or_default(),
        }
    }

    pub(super) fn insert(&mut self, text: &str) {
        self.repository.insert(text, 512);
        self.result = None;
    }

    fn candidate(&self) -> anyhow::Result<MarketSource> {
        if self.custom {
            Ok(MarketSource::custom(
                &self.repository.query,
                self.key.as_deref().unwrap_or_default(),
            )?
            .settled())
        } else {
            MarketSource::official()
        }
    }

    fn choose(&mut self, picker: Picker, index: usize, keys: &[[u8; 32]]) {
        self.menu = None;
        self.result = None;
        match picker {
            Picker::Market => {
                self.custom = index == 1;
                self.editing = self.custom;
            }
            Picker::Signer if index == 0 => self.key = None,
            Picker::Signer => {
                if let Some(key) = keys.get(index - 1) {
                    self.key = Some(STANDARD.encode(key));
                }
            }
        }
    }
}

impl Workspace {
    pub(super) fn open_market_source(&mut self) {
        self.market.menu = None;
        self.market.source_dialog = Some(SourceDialog::new(&self.plugins.source));
    }

    fn close_market_source(&mut self, cx: &mut Context<Self>) {
        self.plugins.cancel_transfer();
        self.market.source_dialog = None;
        self.preedit.clear();
        cx.notify();
    }

    fn submit_market_source(&mut self, save: bool, cx: &mut Context<Self>) {
        if self.plugins.busy || !self.workspace_writable() {
            return;
        }
        let Some(draft) = &mut self.market.source_dialog else {
            return;
        };
        self.preedit.clear();
        draft.editing = false;
        draft.menu = None;
        draft.result = None;
        match draft.candidate() {
            Ok(source) => self.request_market_source(source, save, cx),
            Err(error) => draft.result = Some(Err(error.to_string())),
        }
    }

    pub(crate) fn finish_market_source(
        &mut self,
        save: bool,
        result: Result<usize, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = &mut self.market.source_dialog else {
            return;
        };
        if save && result.is_ok() {
            self.market.source_dialog = None;
            self.market.updates_only = false;
            self.market.search_changed();
            self.market.clear_media();
            self.show(
                self.t(
                    "市场来源已保存，目录已刷新",
                    "Marketplace saved and refreshed",
                ),
                cx,
            );
        } else {
            draft.result = Some(result);
        }
        cx.notify();
    }

    pub(super) fn market_source_key(
        &mut self,
        event: &gpui::KeyDownEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(draft) = &mut self.market.source_dialog else {
            return false;
        };
        let key = &event.keystroke;
        let name = key.key.as_str();
        if let Some((picker, current)) = draft.menu {
            let keys = &self.plugins.trust.keys;
            let count = if picker == Picker::Market {
                2
            } else {
                keys.len() + 1
            };
            draft.menu = match name {
                "up" => Some((picker, (current + count - 1) % count)),
                "down" => Some((picker, (current + 1) % count)),
                "home" => Some((picker, 0)),
                "end" => Some((picker, count - 1)),
                "escape" | "tab" => None,
                "enter" => {
                    draft.choose(picker, current, keys);
                    None
                }
                _ => return true,
            };
        } else if name == "escape" {
            self.close_market_source(cx);
        } else if self.plugins.busy {
            return true;
        } else if name == "enter" {
            self.submit_market_source(key.modifiers.control, cx);
        } else if name == "tab" && draft.custom {
            draft.editing = !draft.editing;
        } else if !draft.editing {
            if matches!(name, "down" | "up") {
                draft.menu = Some((Picker::Market, usize::from(draft.custom)));
            }
        } else if key.modifiers.control {
            match name {
                "a" => draft.repository.select_all(),
                "v" if !event.is_held => self.paste(cx),
                "c" | "x" if draft.repository.selected() => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                        draft.repository.selected_text().to_owned(),
                    ));
                    if name == "x" {
                        draft.repository.edit("delete");
                        draft.result = None;
                    }
                }
                _ => return false,
            }
        } else if matches!(
            name,
            "backspace" | "delete" | "left" | "right" | "home" | "end"
        ) {
            draft.repository.edit(name);
            if matches!(name, "backspace" | "delete") {
                draft.result = None;
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn market_source_picker(
        &self,
        picker: Picker,
        draft: &SourceDialog,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let (id, options, selected) = match picker {
            Picker::Market => (
                "market-source-type",
                vec![
                    self.t("官方市场（默认）", "Official (default)").to_owned(),
                    self.t("自定义市场", "Custom marketplace").to_owned(),
                ],
                Some(usize::from(draft.custom)),
            ),
            Picker::Signer => {
                let keys = &self.plugins.trust.keys;
                let mut choices = vec![self.t("官方签名", "Official signing key").to_owned()];
                choices.extend(keys.iter().map(fingerprint));
                let selected = match &draft.key {
                    None => Some(0),
                    Some(key) => keys
                        .iter()
                        .position(|k| STANDARD.encode(k) == *key)
                        .map(|i| i + 1),
                };
                ("market-source-key", choices, selected)
            }
        };
        let open = draft.menu.is_some_and(|(active, _)| active == picker);
        let label = selected
            .map(|i| options[i].as_str())
            .unwrap_or_else(|| self.t("原公钥已移除，请重新选择", "Key removed — select another"));
        let trigger = button(
            p.button(id, "")
                .flex_1()
                .min_w_0()
                .h(px(34.))
                .justify_start()
                .child(
                    text(label, 13., if selected.is_none() { p.red } else { p.text })
                        .min_w_0()
                        .flex_1()
                        .truncate(),
                )
                .child(icon(if open { "ChevronUp" } else { DOWN }, 14., p.muted)),
            !self.plugins.busy,
            cx,
            move |ui, _| {
                if let Some(d) = &mut ui.market.source_dialog {
                    d.editing = false;
                    d.menu = (!open).then_some((picker, selected.unwrap_or_default()));
                }
            },
        );
        let host = row().flex_1().min_w_0().relative().child(trigger);
        let Some((active, highlight)) = draft.menu else {
            return host;
        };
        if active != picker {
            return host;
        }
        let menu = p
            .floating_menu("market-source-menu")
            .w(px(308.))
            .max_h(px(184.))
            .overflow_y_scroll()
            .on_mouse_down_out(cx.listener(move |ui, _, _, cx| {
                if let Some(d) = &mut ui.market.source_dialog
                    && d.menu.is_some_and(|m| m.0 == picker)
                {
                    d.menu = None;
                    cx.notify();
                }
            }))
            .children(options.into_iter().enumerate().map(|(index, label)| {
                let checked = selected == Some(index);
                option_row(("source-option", index), index == highlight, p)
                    .child(
                        text(label, 12., if checked { p.accent } else { p.text })
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    )
                    .when(checked, |d| d.child(icon(CHECK, 14., p.accent)))
                    .on_mouse_move(cx.listener(move |ui, _, _, cx| {
                        if let Some(d) = &mut ui.market.source_dialog
                            && d.menu.is_some_and(|m| m != (picker, index))
                        {
                            d.menu = Some((picker, index));
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |ui, _, window, cx| {
                        if let Some(d) = &mut ui.market.source_dialog {
                            d.choose(picker, index, &ui.plugins.trust.keys);
                            window.focus(&ui.focus, cx);
                            cx.notify();
                        }
                    }))
            }));
        host.child(
            div().absolute().left_0().top(px(38.)).child(
                gpui::deferred(
                    gpui::anchored()
                        .position_mode(gpui::AnchoredPositionMode::Local)
                        .snap_to_window_with_margin(px(8.))
                        .child(menu),
                )
                .with_priority(4),
            ),
        )
    }

    fn market_repository(
        &self,
        draft: &SourceDialog,
        p: Theme,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let placeholder = self.t(
            "所有者/仓库，或 GitHub 仓库地址",
            "owner/repo or GitHub URL",
        );
        let address = if draft.custom {
            &draft.repository.query
        } else {
            &draft.official
        };
        let editing = draft.custom && !self.plugins.busy;
        let field = if draft.editing {
            self.line_field(&draft.repository, placeholder, p, cx)
        } else {
            row()
                .flex_1()
                .min_w_0()
                .px(px(10.))
                .child(
                    text(
                        if address.is_empty() {
                            placeholder
                        } else {
                            address
                        },
                        13.,
                        if editing && !address.is_empty() {
                            p.text
                        } else {
                            p.sub
                        },
                    )
                    .flex_1()
                    .min_w_0()
                    .truncate(),
                )
                .when(!draft.custom, |d| d.child(icon(GLOBE, 13., p.muted)))
        };
        row()
            .id("source-repository")
            .min_w_0()
            .flex_1()
            .h(px(34.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(if draft.editing { p.accent } else { p.line }))
            .when(!draft.custom, |d| d.bg(rgb(p.bg)))
            .child(field.border_0())
            .when(editing, |d| {
                d.cursor_text().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, e: &MouseDownEvent, window, cx| {
                        window.focus(&ui.focus, cx);
                        if let Some(draft) = &mut ui.market.source_dialog
                            && !draft.editing
                        {
                            draft.editing = true;
                            draft.repository.press(e.position);
                        }
                        cx.notify();
                    }),
                )
            })
    }

    pub(crate) fn market_source_dialog(&self, p: Theme, cx: &Context<Self>) -> Option<Div> {
        let draft = self
            .market
            .source_dialog
            .as_ref()
            .filter(|_| self.on_plugin_page())?;
        let idle = !self.plugins.busy && self.workspace_writable();
        let setting = |label: &'static str| {
            row()
                .flex_none()
                .gap(px(12.))
                .min_w_0()
                .child(text(label, 13., p.sub).w(px(90.)).flex_none())
        };
        let (color, status) = if self.plugins.busy {
            (
                p.accent,
                self.t("正在连接并验证签名…", "Connecting and verifying…")
                    .to_owned(),
            )
        } else {
            match &draft.result {
                Some(Ok(n)) => (
                    p.green,
                    format!(
                        "{} · {n} {}",
                        self.t("连接正常", "Connected"),
                        self.t("个可用条目", "available entries")
                    ),
                ),
                Some(Err(_)) => (p.red, self.t("验证失败", "Verification failed").to_owned()),
                None => (p.muted, self.t("尚未测试", "Not tested").to_owned()),
            }
        };
        let mut body = col()
            .id("market-source-content")
            .min_h_0()
            .overflow_y_scroll()
            .p(px(20.))
            .gap(px(14.))
            .child(
                setting(self.t("市场来源", "Marketplace")).child(self.market_source_picker(
                    Picker::Market,
                    draft,
                    p,
                    cx,
                )),
            )
            .child(
                setting(self.t("仓库地址", "Repository"))
                    .child(self.market_repository(draft, p, cx)),
            );
        if draft.custom {
            body = body.child(setting(self.t("签名来源", "Signing key")).child(self.market_source_picker(Picker::Signer, draft, p, cx)))
                .child(text(self.t("第三方市场需先在「本地安装 → 开发者与信任」添加公钥，再选择对应指纹。",
                    "For third-party markets, add the key under Install locally → Developer & trust, then select its fingerprint."), 12., p.muted).line_height(px(18.)));
        }
        body = body
            .child(
                setting(self.t("连接状态", "Connection")).child(
                    row()
                        .gap(px(7.))
                        .child(dot(color))
                        .child(text(status, 13., color)),
                ),
            )
            .child(setting(self.t("网络代理", "Proxy")).child(text(
                self.t("跟随全局配置", "Use global settings"),
                13.,
                p.text,
            )));
        if let Some(Err(error)) = &draft.result {
            body = body.child(message(error, p.red, p));
        }
        let header = row()
            .flex_none()
            .px(px(20.))
            .py(px(14.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(p.line))
            .child(icon(GEAR, 17., p.accent))
            .child(
                text(self.t("插件市场设置", "Marketplace settings"), 15., p.text)
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1(),
            )
            .child(button(
                p.icon_button("source-close", CROSS)
                    .tooltip(p.tip(self.t("关闭", "Close"))),
                true,
                cx,
                Self::close_market_source,
            ));
        let actions = row()
            .flex_none()
            .flex_wrap()
            .gap(px(8.))
            .px(px(20.))
            .py(px(14.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(button(
                p.button("source-default", self.t("恢复默认", "Reset to default")),
                idle && draft.custom,
                cx,
                |ui, _| {
                    if let Some(d) = &mut ui.market.source_dialog {
                        d.choose(Picker::Market, 0, &[]);
                    }
                },
            ))
            .child(div().flex_1())
            .child(button(
                p.button("source-test", self.t("测试连接", "Test connection")),
                idle,
                cx,
                |ui, cx| ui.submit_market_source(false, cx),
            ))
            .child(button(
                p.button("source-cancel", self.t("取消", "Cancel")),
                true,
                cx,
                Self::close_market_source,
            ))
            .child(button(
                p.primary("source-save").child(self.t("保存", "Save")),
                idle,
                cx,
                |ui, cx| ui.submit_market_source(true, cx),
            ));
        let dialog = card(p)
            .id("market-source-dialog")
            .occlude()
            .w(px(500.))
            .max_w_full()
            .max_h_full()
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body)
            .child(actions);
        Some(
            col()
                .absolute()
                .inset_0()
                .occlude()
                .items_center()
                .justify_center()
                .p(px(16.))
                .bg(gpui::rgba(0x00000070))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, _, _, cx| {
                        cx.stop_propagation();
                        ui.close_market_source(cx);
                    }),
                )
                .child(dialog),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_draft_preserves_custom_input_but_never_reuses_a_success_after_edits() {
        let saved = MarketSource::custom("example/market", "").unwrap();
        let mut draft = SourceDialog::new(&saved);
        draft.choose(Picker::Market, 1, &[]);
        draft.result = Some(Ok(3));
        draft.insert("https://github.com/example/another.git");
        assert!(draft.result.is_none());
        assert_eq!(draft.candidate().unwrap().repository, "example/another");
        draft.choose(Picker::Market, 0, &[]);
        assert!(!draft.custom && !draft.editing);
        draft.choose(Picker::Market, 1, &[]);
        assert_eq!(draft.candidate().unwrap().repository, "example/another");
        assert_eq!(SourceDialog::new(&saved).candidate().unwrap(), saved);
    }

    #[test]
    fn source_signer_is_pinned_by_value_and_reset_does_not_save_the_draft() {
        let saved = MarketSource::custom("example/market", "").unwrap();
        let mut draft = SourceDialog::new(&saved);
        let key = ed25519_dalek::SigningKey::from_bytes(&[7; 32])
            .verifying_key()
            .to_bytes();
        draft.result = Some(Ok(1));
        draft.choose(Picker::Signer, 1, &[key]);
        assert!(draft.result.is_none());
        assert_eq!(draft.candidate().unwrap().key, Some(STANDARD.encode(key)));
        draft.choose(Picker::Signer, 0, &[key]);
        assert_eq!(draft.candidate().unwrap(), saved);
    }
}
