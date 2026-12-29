use super::{Code, LIMIT, Line, available, model_name, provider, valid_prompt};
use crate::{
    editor::{provider::code::Slot, tool_icon},
    settings::Section,
    style::{Theme, col, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{
    ClipboardItem, Context, Div, FontWeight, Keystroke, MouseButton, MouseDownEvent, div,
    prelude::*, px, rgb,
};

const STARS: &str = "Sparkles";
const DOWN: &str = "ChevronDown";

impl Workspace {
    pub(crate) fn reset_naming_panel(&mut self) {
        let mut prompt = Code::new(&self.prefs.history_naming.prompt);
        prompt.buffer.notes = true;
        let state = &mut self.sessions.naming;
        state.blur();
        state.prompt = Some(prompt);
    }

    fn focus_naming(&mut self) {
        self.blur_source();
        self.sessions.recovery.close();
        self.sessions.naming.blur();
    }

    pub(crate) fn history_prompt_mut(&mut self, activate: bool) -> Option<&mut Code> {
        if !self.in_history_sources() {
            return None;
        }
        if activate {
            self.focus_naming();
            self.sessions.naming.editing = true;
        }
        let state = &mut self.sessions.naming;
        if !state.editing {
            return None;
        }
        state.prompt.as_mut()
    }

    pub(crate) fn history_prompt(&self) -> Option<&Code> {
        self.sessions.naming.prompt.as_ref()
    }

    pub(in crate::session_history) fn naming_insert(&mut self, text: &str) -> bool {
        if let Some(prompt) = self.history_prompt_mut(false) {
            prompt.insert(text);
        } else if let Some(model) = self.sessions.naming.model.as_mut() {
            model.insert(text, 512);
        } else {
            return false;
        }
        true
    }

    pub(in crate::session_history) fn naming_key(
        &mut self,
        key: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let state = &mut self.sessions.naming;
        let ctrl = key.modifiers.control;
        if key.key == "escape"
            && (state.editing || state.model.is_some() || state.choosing || state.models.is_some())
        {
            self.focus_naming();
        } else if let Some(model) = state.model.as_mut() {
            match key.key.as_str() {
                "enter" => self.save_naming_model(cx),
                "s" if ctrl => self.save_naming_model(cx),
                "a" if ctrl => model.select_all(),
                "v" if ctrl => self.paste(cx),
                "c" | "x" if ctrl && model.selected() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        model.selected_text().to_owned(),
                    ));
                    if key.key == "x" {
                        model.edit("delete");
                    }
                }
                name @ ("left" | "right" | "backspace" | "delete" | "home" | "end") => {
                    model.edit(name)
                }
                _ => return false,
            }
        } else if let Some(prompt) = self.history_prompt_mut(false) {
            if ctrl && key.key == "s" {
                self.save_naming_prompt(false, cx);
            } else {
                return prompt.key(key, cx);
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }

    fn save_naming(&mut self, cx: &mut Context<Self>) {
        self.focus_naming();
        self.save_provider_change(
            self.t("已保存智能命名设置", "Smart naming settings saved")
                .into(),
            cx,
        );
    }

    fn save_naming_model(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let Some(line) = self.sessions.naming.model.as_ref() else {
            return;
        };
        let model = line.query.trim();
        if !model_name(model) {
            self.show(self.t("模型名称格式无效", "Invalid model name"), cx);
            return;
        }
        self.prefs.history_naming.model = model.to_owned();
        self.save_naming(cx);
    }

    fn save_naming_prompt(&mut self, reset: bool, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let Some(prompt) = self.history_prompt() else {
            return;
        };
        if !reset && (!valid_prompt(prompt.raw()) || prompt.error) {
            self.show(
                self.t(
                    "提示词不得超过 4096 字节，且不能含空字符",
                    "Prompt must be at most 4096 bytes without NUL",
                ),
                cx,
            );
            return;
        }
        self.prefs.history_naming.prompt = if reset {
            String::new()
        } else {
            prompt.raw().trim().to_owned()
        };
        self.reset_naming_panel();
        self.save_naming(cx);
    }

    fn choose_naming_provider(&mut self, id: Option<u64>, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let model = if let Some(id) = id {
            let Some(p) = self
                .prefs
                .providers
                .iter()
                .find(|p| p.id == id && available(p, &self.prefs))
            else {
                self.show(
                    self.t(
                        "请先补全供应商地址和可用密钥",
                        "Configure the provider URL and an active key first",
                    ),
                    cx,
                );
                return;
            };
            p.effective_models(&self.prefs)
                .into_iter()
                .next()
                .unwrap_or_default()
        } else {
            String::new()
        };
        let config = &mut self.prefs.history_naming;
        if config.provider != id {
            config.provider = id;
            config.model = model;
            config.enabled_at = None;
        }
        self.save_naming(cx);
    }

    fn toggle_naming(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let on = self.prefs.history_naming.enabled_at.is_some();
        if !on
            && (provider(&self.prefs).is_none_or(|p| !available(p, &self.prefs))
                || !model_name(&self.prefs.history_naming.model))
        {
            self.show(
                self.t(
                    "请先选择有效的供应商和模型",
                    "Select a valid provider and model first",
                ),
                cx,
            );
            return;
        }
        self.prefs.history_naming.enabled_at =
            (!on).then(|| jiff::Timestamp::now().as_millisecond());
        self.save_naming(cx);
    }

    fn naming_options(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.sessions.naming;
        let config = &self.prefs.history_naming;
        let selected = provider(&self.prefs);
        let empty = self.t("请选择供应商", "Choose a provider");
        let mut left = col()
            .flex_1()
            .min_w(px(210.))
            .gap(px(5.))
            .child(text(self.t("供应商", "Provider"), 12., p.sub))
            .child(
                p.button("title-provider", "")
                    .justify_between()
                    .when_some(selected, |d, pv| d.child(tool_icon(pv.tool, p)))
                    .child(
                        text(
                            selected.map_or(empty, |pv| pv.name.as_str()),
                            13.,
                            if selected.is_some() { p.text } else { p.muted },
                        )
                        .flex_1()
                        .truncate(),
                    )
                    .child(icon(DOWN, 15., p.sub))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        let opening = !ui.sessions.naming.choosing;
                        ui.focus_naming();
                        ui.sessions.naming.choosing = opening;
                        cx.notify();
                    })),
            );
        if state.choosing {
            let mut menu = col()
                .id("history-provider-list")
                .max_h(px(170.))
                .overflow_y_scroll()
                .child(
                    p.button("title-unset", self.t("不使用", "None"))
                        .justify_start()
                        .on_click(cx.listener(|ui, _, _, cx| ui.choose_naming_provider(None, cx))),
                );
            for pv in self
                .prefs
                .providers
                .iter()
                .filter(|pv| pv.managed.is_some() && self.prefs.provider_enabled(pv.id))
            {
                let id = pv.id;
                menu =
                    menu.child(
                        p.button(("title-provider", id), "")
                            .justify_start()
                            .child(tool_icon(pv.tool, p))
                            .child(text(&pv.name, 13., p.text).truncate())
                            .when(config.provider == Some(id), |d| d.bg(rgb(p.active)))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.choose_naming_provider(Some(id), cx)
                            })),
                    );
            }
            left = left.child(menu);
        }
        let hint = self.t("选择或输入模型名称", "Choose or type a model");
        let field = row()
            .id("title-model")
            .h(px(32.))
            .flex_1()
            .min_w_0()
            .px(px(10.))
            .rounded_md()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(if state.model.is_some() {
                p.accent
            } else {
                p.line
            }))
            .when(selected.is_some(), |d| {
                d.cursor_text().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|ui, e: &MouseDownEvent, _, cx| {
                        if ui.sessions.naming.model.is_none() {
                            ui.focus_naming();
                            let mut line = Line::from_text(ui.prefs.history_naming.model.clone());
                            line.press(e.position);
                            ui.sessions.naming.model = Some(line);
                        }
                        cx.notify();
                    }),
                )
            })
            .child(if let Some(line) = &state.model {
                self.line_field(line, hint, p, cx)
            } else if config.model.is_empty() {
                text(hint, 13., p.muted).truncate()
            } else {
                text(&config.model, 13., p.text).truncate()
            });
        let mut right = col()
            .flex_1()
            .min_w(px(210.))
            .gap(px(5.))
            .child(text(self.t("模型", "Model"), 12., p.sub))
            .child(
                row()
                    .gap(px(4.))
                    .child(field)
                    .when(state.model.is_some(), |d| {
                        d.child(
                            p.button("title-save-model", self.t("保存", "Save"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.save_naming_model(cx))),
                        )
                    })
                    .when(selected.is_some(), |d| {
                        d.child(p.icon_button("title-choices", DOWN).on_click(cx.listener(
                            |ui, _, _, cx| {
                                let opening = ui.sessions.naming.models.is_none();
                                ui.focus_naming();
                                if opening {
                                    ui.sessions.naming.models = provider(&ui.prefs)
                                        .map(|pv| pv.effective_models(&ui.prefs));
                                }
                                cx.notify();
                            },
                        )))
                    }),
            );
        if let Some(models) = &state.models {
            let mut menu = col()
                .id("history-model-list")
                .max_h(px(170.))
                .overflow_y_scroll();
            if models.is_empty() {
                menu = menu.child(text(
                    self.t("暂无预设，请手动输入", "No presets. Enter a model name."),
                    12.,
                    p.sub,
                ));
            }
            for (i, name) in models.iter().enumerate() {
                let model = name.clone();
                menu = menu.child(
                    p.button(("title-model", i), "")
                        .justify_start()
                        .child(text(name, 13., p.text).truncate())
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.sessions.naming.model = Some(Line::from_text(model.clone()));
                            ui.save_naming_model(cx);
                        })),
                );
            }
            right = right.child(menu);
        }
        row()
            .gap(px(12.))
            .items_start()
            .flex_wrap()
            .child(left)
            .child(right)
    }

    pub(in crate::session_history) fn naming_panel(&self, p: Theme, cx: &Context<Self>) -> Div {
        let config = &self.prefs.history_naming;
        let on = config.enabled_at.is_some();
        let title = row()
            .gap(px(8.))
            .flex_wrap()
            .child(p.home(STARS, 17., p.accent))
            .child(
                text(
                    self.t("历史会话智能命名", "Smart session titles"),
                    15.,
                    p.text,
                )
                .font_weight(FontWeight::SEMIBOLD),
            )
            .child(div().flex_1())
            .child(text(
                self.t("自动生成新会话标题", "Auto-title new sessions"),
                12.,
                p.sub,
            ))
            .child(
                self.switch_view("title-auto", on, p)
                    .on_click(cx.listener(|ui, _, _, cx| ui.toggle_naming(cx))),
            );
        let privacy = self.t(
            "仅向所选模型发送首条用户消息和命名提示词，可能产生费用。标题仅保存在本机，不修改原始会话。",
            "Only the first user message and title prompt go to the selected model. Charges may apply. Titles are saved locally without changing the transcript.",
        );
        let mut panel = col()
            .gap(px(9.))
            .flex_none()
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.rail))
            .p(px(16.))
            .child(title)
            .child(text(privacy, 12., p.sub).line_height(px(18.)))
            .child(self.naming_options(p, cx));
        if let Some(prompt) = self.history_prompt() {
            let active = self.sessions.naming.editing;
            let valid = valid_prompt(prompt.raw()) && !prompt.error;
            panel = panel
                .child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(text(self.t("自定义提示词", "Custom prompt"), 13., p.text))
                        .child(text(
                            self.t(
                                "留空使用内置提示词",
                                "Leave blank to use the built-in prompt",
                            ),
                            12.,
                            p.sub,
                        )),
                )
                .child(self.code_box(Slot::HistoryPrompt, prompt, active, 88., p, cx))
                .child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .flex_wrap()
                        .child(text(
                            format!(
                                "{} / {LIMIT} {}",
                                prompt.raw().len(),
                                self.t("字节", "bytes")
                            ),
                            11.,
                            if valid { p.sub } else { p.red },
                        ))
                        .child(div().flex_1())
                        .child(
                            p.primary("title-save")
                                .h(px(30.))
                                .text_size(px(12.))
                                .child(self.t("保存 Prompt", "Save prompt"))
                                .when(!valid || config.prompt == prompt.raw(), |d| d.opacity(0.55))
                                .on_click(
                                    cx.listener(|ui, _, _, cx| ui.save_naming_prompt(false, cx)),
                                ),
                        )
                        .child(
                            p.button("title-reset", self.t("恢复内置默认", "Restore default"))
                                .on_click(
                                    cx.listener(|ui, _, _, cx| ui.save_naming_prompt(true, cx)),
                                ),
                        ),
                );
        }
        let hint = if on {
            self.t(
                "只在打开启用后新建的 Claude / Codex 原生主会话时自动生成，不补发旧会话。",
                "Only new native Claude / Codex main sessions opened after enabling are titled automatically.",
            )
        } else {
            self.t(
                "未开启自动生成，仍可在 Claude / Codex 会话详情中手动生成标题。",
                "Automatic generation is off. Generate titles manually from Claude / Codex session details.",
            )
        };
        panel.child(text(hint, 12., p.sub)).child(
            row().child(
                p.button(
                    "title-settings",
                    self.t("打开供应商设置", "Open provider settings"),
                )
                .on_click(cx.listener(|ui, _, _, cx| {
                    ui.catalog.clear_target();
                    ui.section = Section::Providers;
                    ui.navigate(Page::Settings, cx);
                })),
            ),
        )
    }

    pub(in crate::session_history) fn naming_button(
        &self,
        id: u64,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        if self.sessions.entry(id).is_none_or(|e| {
            !(e.adapter.is_none() || e.adapter == Some(super::super::adapters::Kind::Antigravity))
        }) {
            return div();
        }
        if self
            .sessions
            .naming
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| *pending == id)
        {
            return p.badge(self.t("生成中…", "Generating…"));
        }
        let exists = self
            .prefs
            .history_notes
            .get(&id)
            .is_some_and(|n| !n.generated.title.is_empty());
        let action = if exists {
            self.t("重新生成标题", "Regenerate title")
        } else {
            self.t("生成智能标题", "Generate title")
        };
        row().child(
            p.button("generate-session-title", "")
                .h(px(28.))
                .px(px(8.))
                .gap(px(5.))
                .bg(rgb(p.panel))
                .rounded(px(10.))
                .border_0()
                .text_color(rgb(p.accent))
                .child(icon(STARS, 13., p.accent))
                .child(action)
                .on_click(cx.listener(move |ui, _, _, cx| ui.generate_title(id, false, cx))),
        )
    }
}
