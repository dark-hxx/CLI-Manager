use super::*;
use crate::model::Language;
use gpui::{ElementId, div};

fn chip_icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    size: f32,
    tip: &'static str,
    p: Theme,
) -> gpui::Stateful<Div> {
    row()
        .id(id)
        .size(px(22.))
        .justify_center()
        .rounded(px(6.))
        .flex_none()
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(p.hover)))
        .active(move |s| s.bg(rgb(p.pressed)))
        .tooltip(p.tip(tip))
        .child(icon(glyph, size, p.muted))
}

fn danger_button(
    id: impl Into<ElementId>,
    label: &'static str,
    height: f32,
    px_pad: f32,
    radius: f32,
    font_size: f32,
    p: Theme,
) -> gpui::Stateful<Div> {
    let hover = crate::settings::mix(p.red, 0, 12);
    let pressed = crate::settings::mix(p.red, 0, 22);
    row()
        .id(id)
        .h(px(height))
        .px(px(px_pad))
        .gap(px(BUTTON_GAP))
        .justify_center()
        .rounded(px(radius))
        .flex_none()
        .cursor_pointer()
        .bg(rgb(p.red))
        .text_color(rgb(0xffffff))
        .text_size(gpui::rems(font_size / 16.))
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(rgb(hover)))
        .active(move |s| s.bg(rgb(pressed)))
        .child(label)
}

impl Workspace {
    fn is_zh(&self) -> bool {
        self.prefs.lang == Language::Chinese
    }

    fn fmt_lang(&self, zh: impl FnOnce() -> String, en: impl FnOnce() -> String) -> String {
        if self.is_zh() { zh() } else { en() }
    }

    fn profile_name(&self, index: usize, num: usize) -> String {
        if let Some(custom) = self
            .prefs
            .appearance
            .layout_names
            .get(index)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
        {
            return custom.to_owned();
        }
        format!("{} {num}", self.t("方案", "Profile"))
    }

    fn profile_display_num(&self, index: usize) -> Option<usize> {
        let tool = self.prefs.appearance.layouts.get(index)?.tool();
        self.prefs
            .appearance
            .layouts
            .iter()
            .enumerate()
            .filter(|(_, v)| v.tool() == tool)
            .position(|(i, _)| i == index)
            .map(|n| n + 1)
    }

    fn profile_summary(&self, profile: &Profile) -> String {
        let (lines, items) = profile.counts();
        match profile {
            Profile::Codex(_) => {
                self.fmt_lang(|| format!("{items} 项组件"), || format!("{items} items"))
            }
            Profile::Claude(_) => self.fmt_lang(
                || format!("{lines} 行 · {items} 项组件"),
                || format!("{lines} lines · {items} items"),
            ),
            Profile::Agy(v) => {
                let mode = [
                    self.t("原生", "Native"),
                    self.t("自定义", "Custom"),
                    self.t("叠加原生", "Stacked"),
                ]
                .get(v.mode)
                .copied()
                .unwrap_or("");
                self.fmt_lang(
                    || format!("{mode} · {lines} 行 · {items} 项"),
                    || format!("{mode} · {lines} lines · {items} items"),
                )
            }
        }
    }

    fn commit_profile_editor(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = self.preferences.native.profile_editor else {
            return;
        };
        if !self.provider_writable(cx) {
            return;
        }
        let raw = self.preferences.native.profile_draft.query.clone();
        let trimmed = sanitize_profile_name(&raw);
        let default_prefix = self.t("方案", "Profile");
        match mode {
            ProfileEditor::New => {
                if self.prefs.appearance.layouts.len() >= 24 {
                    self.show(self.t("最多保存 24 个方案", "Up to 24 profiles"), cx);
                    return;
                }
                let profile = self.current_profile();
                let tool = profile.tool();
                let next_num = self
                    .prefs
                    .appearance
                    .layouts
                    .iter()
                    .filter(|v| v.tool() == tool)
                    .count()
                    + 1;
                let default_label = format!("{default_prefix} {next_num}");
                let stored = if trimmed == default_label {
                    ""
                } else {
                    trimmed.as_str()
                };
                let index = push_profile(&mut self.prefs.appearance, profile, stored);
                self.preferences.native.active_profile = Some(index);
                self.preferences.native.profile_editor = None;
                self.preferences.native.profile_draft = Line::default();
                self.preedit.clear();
                self.save();
                let shown = self.profile_name(index, next_num);
                let msg = self.fmt_lang(
                    || format!("已保存方案「{shown}」"),
                    || format!("Saved profile \"{shown}\""),
                );
                self.show(msg, cx);
            }
            ProfileEditor::Rename(index) => {
                if index >= self.prefs.appearance.layouts.len() {
                    self.preferences.native.profile_editor = None;
                    cx.notify();
                    return;
                }
                let num = self.profile_display_num(index).unwrap_or(1);
                let default_label = format!("{default_prefix} {num}");
                let stored = if trimmed == default_label {
                    ""
                } else {
                    trimmed.as_str()
                };
                rename_profile(&mut self.prefs.appearance, index, stored);
                self.preferences.native.profile_editor = None;
                self.preferences.native.profile_draft = Line::default();
                self.preedit.clear();
                self.save();
                let shown = self.profile_name(index, num);
                let msg = self.fmt_lang(
                    || format!("已重命名为「{shown}」"),
                    || format!("Renamed to \"{shown}\""),
                );
                self.show(msg, cx);
            }
        }
        cx.notify();
    }

    pub(in crate::settings) fn native_profile_input(
        &mut self,
        input: &str,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.preferences.native.editing_profile() {
            return false;
        }
        self.preferences
            .native
            .profile_draft
            .insert(input, MAX_PROFILE_NAME);
        cx.notify();
        true
    }

    pub(in crate::settings) fn native_profile_key(
        &mut self,
        key: &Keystroke,
        cx: &mut Context<Self>,
    ) -> bool {
        let k = key.key.as_str();
        let m = key.modifiers;
        let ctrl = m.control && !m.alt && !m.shift;
        if self.preferences.native.editing_profile() {
            let line = &mut self.preferences.native.profile_draft;
            match k {
                "escape" => {
                    self.preferences.native.profile_editor = None;
                    self.preferences.native.profile_draft = Line::default();
                    self.preedit.clear();
                }
                "enter" => {
                    self.commit_profile_editor(cx);
                    return true;
                }
                "tab" => return true,
                "a" if ctrl => line.select_all(),
                "v" if ctrl => self.paste(cx),
                "c" if ctrl && line.selected() => {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        line.selected_text().to_owned(),
                    ));
                }
                "left" | "right" | "home" | "end" | "delete" | "backspace" => line.edit(k),
                _ => return m.control || m.alt,
            }
            cx.notify();
            return true;
        }
        if k == "escape" && self.preferences.native.status_distro_menu {
            self.preferences.native.status_distro_menu = false;
            cx.notify();
            return true;
        }
        false
    }

    pub(in crate::settings) fn native_dismiss_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .preferences
            .native
            .confirm_delete_profile
            .take()
            .is_some()
            || self.preferences.native.review.take().is_some()
        {
            cx.notify();
            return true;
        }
        false
    }

    fn review_row(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        let Some(plan) = self
            .preferences
            .native
            .review
            .as_ref()
            .filter(|r| r.tool == tool && self.ready(r))
        else {
            return col();
        };
        let removing = plan.removing();
        let accent = if removing { p.red } else { p.primary };
        let (title, badge, confirm_label) = match plan.action {
            Action::Remove => (
                self.t("移除托管配置", "Remove managed configuration"),
                self.t("移除", "Remove"),
                self.t("确认移除", "Confirm remove"),
            ),
            Action::Install => (
                self.t("安装状态栏配置", "Install status line configuration"),
                self.t("新增", "Install"),
                self.t("确认安装", "Confirm install"),
            ),
            _ => (
                self.t("更新状态栏配置", "Update status line configuration"),
                self.t("更新", "Update"),
                self.t("确认更新", "Confirm update"),
            ),
        };
        let location = plan
            .distro
            .as_deref()
            .map(|d| format!("WSL · {d}"))
            .unwrap_or_else(|| self.t("本机", "Local").to_owned());
        let scope = format!("{} · {location}", plan.tool.label());
        let target_path = plan.path.display().to_string();
        let exe_path = std::env::current_exe()
            .unwrap_or_default()
            .display()
            .to_string();
        let mono = self.prefs.appearance.mono_font().to_owned();
        let busy = self.preferences.native.busy;
        let card_bg = rgba((accent << 8) | if p.light_surface() { 0x0a } else { 0x18 });
        let card_border = rgba((accent << 8) | if p.light_surface() { 0x52 } else { 0x66 });
        let badge_bg = rgba((accent << 8) | if p.light_surface() { 0x1a } else { 0x2e });
        let detail_line = |id: &'static str, label: &'static str, value: String| {
            row()
                .gap(px(10.))
                .min_w_0()
                .child(text(label, 12., p.muted).w(px(68.)).flex_none())
                .child(
                    text(value.clone(), 12., p.text)
                        .id(id)
                        .font_family(mono.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .tooltip(p.tip(value)),
                )
        };
        let confirm_btn = if removing {
            danger_button(
                "native-apply",
                confirm_label,
                BUTTON_HEIGHT,
                12.,
                BUTTON_RADIUS,
                12.,
                p,
            )
        } else {
            p.primary("native-apply").px(px(12.)).child(confirm_label)
        };
        col()
            .flex_none()
            .gap(px(10.))
            .p(px(12.))
            .rounded_lg()
            .border_1()
            .border_color(card_border)
            .bg(card_bg)
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(icon(
                        if removing { "CircleAlert" } else { "Info" },
                        15.,
                        accent,
                    ))
                    .child(text(title, 13., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .px(px(6.))
                            .py(px(2.))
                            .rounded_sm()
                            .bg(badge_bg)
                            .text_color(rgb(accent))
                            .child(badge),
                    )
                    .child(p.badge(scope)),
            )
            .child(
                col()
                    .flex_none()
                    .gap(px(6.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded_md()
                    .bg(rgb(p.panel))
                    .border_1()
                    .border_color(rgb(p.line))
                    .child(detail_line(
                        "native-review-target",
                        self.t("目标文件", "Target file"),
                        target_path,
                    ))
                    .child(detail_line(
                        "native-review-exe",
                        self.t("程序路径", "Executable"),
                        exe_path,
                    )),
            )
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .justify_between()
                    .child(
                        text(
                            self.t(
                                "原文件将在同目录备份（可能含敏感数据），不会自动授信，请核对上方路径。",
                                "A backup is kept beside the file (may contain sensitive data). No automatic trust — verify paths above.",
                            ),
                            12.,
                            p.sub,
                        )
                        .flex_1()
                        .min_w(px(220.)),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap(px(8.))
                            .child(
                                p.button("native-cancel", self.t("取消", "Cancel"))
                                    .bg(rgb(p.panel))
                                    .border_color(rgb(p.line))
                                    .on_click(cx.listener(|ui, _, _, cx| {
                                        ui.preferences.native.review = None;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                confirm_btn
                                    .when(busy, |el| el.opacity(0.55).cursor_default())
                                    .when(!busy, |el| {
                                        el.on_click(cx.listener(|ui, _, _, cx| {
                                            if let Some(plan) = ui.preferences.native.review.take()
                                            {
                                                ui.apply_native_review(plan, cx);
                                            }
                                        }))
                                    }),
                            ),
                    ),
            )
    }

    fn env_selector(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.preferences.native;
        let local = self.t("本机", "Local");
        if !cfg!(windows) {
            return row()
                .flex_none()
                .h(px(32.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(8.))
                .bg(rgb(p.bg))
                .border_1()
                .border_color(rgb(p.line))
                .child(icon(TERMINAL, 14., p.muted))
                .child(text(local, 12., p.text).font_weight(FontWeight::MEDIUM));
        }
        let open = state.status_distro_menu;
        let selected = state.distro.clone();
        let current_label = selected
            .as_ref()
            .map(|d| format!("WSL · {d}"))
            .unwrap_or_else(|| local.to_owned());
        let trigger = p
            .button("status-env-trigger", "")
            .h(px(32.))
            .min_w(px(176.))
            .max_w(px(260.))
            .px(px(10.))
            .rounded(px(8.))
            .bg(rgb(p.bg))
            .border_color(rgb(if open { p.accent } else { p.line }))
            .justify_between()
            .tooltip(p.tip(self.t(
                "选择要写入状态栏配置的运行环境",
                "Choose where the status line configuration is applied",
            )))
            .child(
                row()
                    .gap(px(7.))
                    .min_w_0()
                    .flex_1()
                    .child(icon(
                        TERMINAL,
                        14.,
                        if selected.is_some() {
                            p.accent
                        } else {
                            p.muted
                        },
                    ))
                    .child(
                        text(current_label, 12., p.text)
                            .min_w_0()
                            .flex_1()
                            .truncate(),
                    ),
            )
            .child(icon("ChevronsUpDown", 13., p.muted))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |ui, _, _, cx| {
                    let next = !ui.preferences.native.status_distro_menu;
                    ui.preferences.native.status_distro_menu = next;
                    ui.preferences.dropdown = None;
                    ui.preferences.searching_status = false;
                    ui.preferences.native.confirm_delete_profile = None;
                    ui.preedit.clear();
                    if next && !ui.preferences.native.distros_loaded {
                        ui.load_distros(false, cx);
                    }
                    cx.notify();
                }),
            );
        col()
            .relative()
            .flex_none()
            .child(trigger)
            .when(open, |el| {
                let busy = state.busy;
                let distros = state.names.clone();
                let loaded = state.distros_loaded;
                let menu = p
                    .floating_menu("status-env-menu")
                    .w(px(236.))
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                        ui.preferences.native.status_distro_menu = false;
                        cx.notify();
                    }))
                    .child(
                        p.button("status-env-local", "")
                            .w_full()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded_md()
                            .bg(rgb(if selected.is_none() {
                                p.active
                            } else {
                                p.menu_surface()
                            }))
                            .justify_between()
                            .child(
                                row()
                                    .gap(px(7.))
                                    .min_w_0()
                                    .flex_1()
                                    .child(icon(TERMINAL, 13., p.sub))
                                    .child(text(local, 12., p.text).min_w_0().flex_1().truncate()),
                            )
                            .when(selected.is_none(), |d| d.child(icon(CHECK, 14., p.accent)))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if ui.preferences.native.distro.is_some() {
                                    ui.preferences.native.distro = None;
                                    ui.preferences.native.review = None;
                                }
                                ui.preferences.native.status_distro_menu = false;
                                cx.notify();
                            })),
                    )
                    .child(div().h(px(1.)).my(px(4.)).bg(p.menu_separator()))
                    .child(
                        row()
                            .px(px(8.))
                            .py(px(3.))
                            .justify_between()
                            .child(
                                text(self.t("WSL 发行版", "WSL distributions"), 11., p.muted)
                                    .font_weight(FontWeight::MEDIUM),
                            )
                            .child(
                                p.icon_button("status-env-refresh", REFRESH)
                                    .size(px(22.))
                                    .tooltip(p.tip(self.t("刷新 WSL 列表", "Refresh WSL list")))
                                    .when(busy, |d| d.opacity(0.4).cursor_default())
                                    .when(!busy, |d| {
                                        d.on_click(cx.listener(|ui, _, _, cx| {
                                            ui.load_distros(false, cx);
                                        }))
                                    }),
                            ),
                    )
                    .when(busy, |d| {
                        d.child(
                            text(
                                if loaded {
                                    self.t("正在刷新 WSL 发行版…", "Refreshing WSL distributions…")
                                } else {
                                    self.t("正在检测 WSL 发行版…", "Detecting WSL distributions…")
                                },
                                12.,
                                p.muted,
                            )
                            .px(px(8.))
                            .py(px(6.)),
                        )
                    })
                    .when(!busy && distros.is_empty(), |d| {
                        d.child(
                            text(
                                self.t("未发现可用 WSL 发行版", "No WSL distributions found"),
                                12.,
                                p.muted,
                            )
                            .px(px(8.))
                            .py(px(6.)),
                        )
                    })
                    .children(distros.into_iter().enumerate().map(|(i, name)| {
                        let is_selected = selected.as_deref() == Some(name.as_str());
                        p.button(("status-distro", i), "")
                            .w_full()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded_md()
                            .bg(rgb(if is_selected {
                                p.active
                            } else {
                                p.menu_surface()
                            }))
                            .justify_between()
                            .child(
                                row()
                                    .gap(px(7.))
                                    .min_w_0()
                                    .flex_1()
                                    .child(icon(TERMINAL, 13., p.muted))
                                    .child(
                                        text(name.clone(), 12., p.text)
                                            .min_w_0()
                                            .flex_1()
                                            .truncate(),
                                    ),
                            )
                            .when(is_selected, |d| d.child(icon(CHECK, 14., p.accent)))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.preferences.native.distro.as_deref() != Some(name.as_str()) {
                                    ui.preferences.native.distro = Some(name.clone());
                                    ui.preferences.native.review = None;
                                }
                                ui.preferences.native.status_distro_menu = false;
                                cx.notify();
                            }))
                    }));
                el.child(controls::floating(menu))
            })
    }

    fn target_path_strip(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        let path_str = self
            .native_path(tool, false)
            .unwrap_or_default()
            .display()
            .to_string();
        let copy_path = path_str.clone();
        let mono = self.prefs.appearance.mono_font().to_owned();
        row()
            .flex_none()
            .gap(px(8.))
            .px(px(10.))
            .py(px(6.))
            .rounded_md()
            .bg(rgb(p.bg))
            .border_1()
            .border_color(rgb(p.line))
            .child(icon(FILE, 14., p.muted))
            .child(text(self.t("配置文件", "Config file"), 12., p.muted).flex_none())
            .child(
                text(path_str.clone(), 12., p.sub)
                    .id("status-target-path")
                    .font_family(mono)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .tooltip(p.tip(path_str)),
            )
            .child(
                p.icon_button("status-copy-path", COPY)
                    .size(px(24.))
                    .tooltip(p.tip(self.t("复制路径", "Copy path")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        if !copy_path.is_empty() {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_path.clone()));
                            ui.show(ui.t("已复制路径", "Copied path"), cx);
                        }
                    })),
            )
    }

    fn profiles_section(&self, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.preferences.native;
        let a = &self.prefs.appearance;
        let current = self.current_profile();
        let tool_profiles: Vec<(usize, usize)> = a
            .layouts
            .iter()
            .enumerate()
            .filter(|(_, v)| v.tool() == tool)
            .enumerate()
            .map(|(num, (i, _))| (i, num + 1))
            .collect();
        let exact_match = tool_profiles
            .iter()
            .find(|&&(i, _)| a.layouts[i] == current)
            .map(|&(i, _)| i);
        let modified_active = state.active_profile.filter(|&i| {
            exact_match.is_none()
                && a.layouts
                    .get(i)
                    .is_some_and(|v| v.tool() == tool && *v != current)
        });
        let modified_name = modified_active.and_then(|i| {
            tool_profiles
                .iter()
                .find(|&&(idx, _)| idx == i)
                .map(|&(_, num)| self.profile_name(i, num))
        });
        let at_limit = a.layouts.len() >= 24;
        let editing = state.profile_editor;
        let deleting = state.confirm_delete_profile;
        let next_num = tool_profiles.len() + 1;
        let default_new_name = format!("{} {next_num}", self.t("方案", "Profile"));
        let duplicate_name = exact_match.and_then(|i| {
            tool_profiles
                .iter()
                .find(|&&(idx, _)| idx == i)
                .map(|&(_, num)| self.profile_name(i, num))
        });
        let header = row()
            .gap(px(8.))
            .flex_wrap()
            .child(icon(LAYERS, 14., p.sub))
            .child(
                text(self.t("配置方案", "Profiles"), 13., p.text).font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                p.badge(format!("{}/24", a.layouts.len()))
                    .id("status-profile-count")
                    .tooltip(p.tip(self.t(
                        "所有 CLI 共用最多 24 个已保存方案",
                        "Up to 24 saved profiles across all CLIs",
                    ))),
            )
            .child(row().flex_1())
            .when_some(modified_active.zip(modified_name), |d, (idx, name)| {
                let update_name = name.clone();
                let tip = self.fmt_lang(
                    || format!("将当前配置覆盖保存到「{name}」"),
                    || format!("Overwrite \"{name}\" with the current layout"),
                );
                d.when(editing.is_none(), |d| {
                    d.child(
                        p.button(
                            "status-update-profile",
                            self.t("更新当前方案", "Update profile"),
                        )
                        .bg(rgb(p.active))
                        .border_color(rgba((p.accent << 8) | 0x66))
                        .text_color(rgb(p.accent))
                        .tooltip(p.tip(tip))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if !ui.provider_writable(cx) {
                                return;
                            }
                            if idx < ui.prefs.appearance.layouts.len() {
                                ui.prefs.appearance.layouts[idx] = ui.current_profile();
                                ui.preferences.native.review = None;
                                ui.preferences.native.confirm_delete_profile = None;
                                ui.save();
                                let msg = ui.fmt_lang(
                                    || format!("已更新方案「{update_name}」"),
                                    || format!("Updated profile \"{update_name}\""),
                                );
                                ui.show(msg, cx);
                                cx.notify();
                            }
                        })),
                    )
                })
            })
            .when(editing != Some(ProfileEditor::New), |d| {
                d.child(
                    p.button("status-save", self.t("保存方案", "Save profile"))
                        .child(icon(ADD, 13., p.sub))
                        .when(at_limit, |btn| {
                            btn.opacity(0.45)
                                .cursor_default()
                                .tooltip(p.tip(self.t("最多保存 24 个方案", "Up to 24 profiles")))
                        })
                        .when(!at_limit, |btn| {
                            let initial = default_new_name.clone();
                            btn.on_click(cx.listener(move |ui, _, win, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                win.focus(&ui.focus, cx);
                                ui.preferences.searching_status = false;
                                ui.preferences.dropdown = None;
                                ui.preferences.native.status_distro_menu = false;
                                ui.preferences.native.confirm_delete_profile = None;
                                ui.preferences.native.profile_editor = Some(ProfileEditor::New);
                                ui.preferences.native.profile_draft =
                                    Line::from_text(initial.clone());
                                ui.preedit.clear();
                                cx.notify();
                            }))
                        }),
                )
            });
        let chips = row()
            .gap(px(8.))
            .flex_wrap()
            .when(tool_profiles.is_empty() && editing.is_none(), |d| {
                d.child(text(
                    self.t(
                        "暂无已保存方案，点击右上角「保存方案」可将当前状态栏布局保存为常用方案。",
                        "No saved profiles yet. Click \"Save profile\" to store the current layout for quick switching.",
                    ),
                    12.,
                    p.muted,
                ))
            })
            .children(tool_profiles.iter().map(|&(i, num)| {
                let name = self.profile_name(i, num);
                let summary = self.profile_summary(&a.layouts[i]);
                let is_matched = exact_match == Some(i);
                let is_modified = modified_active == Some(i);
                if editing == Some(ProfileEditor::Rename(i)) {
                    return row()
                        .flex_none()
                        .gap(px(6.))
                        .p(px(4.))
                        .rounded(px(9.))
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(rgb(p.accent))
                        .child(div().w(px(150.)).child(self.line_field(
                            &state.profile_draft,
                            self.t("方案名称", "Profile name"),
                            p,
                            cx,
                        )))
                        .child(
                            p.primary(("status-rename-save", i))
                                .h(px(26.))
                                .px(px(10.))
                                .child(self.t("保存", "Save"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.commit_profile_editor(cx);
                                })),
                        )
                        .child(
                            p.button(("status-rename-cancel", i), self.t("取消", "Cancel"))
                                .h(px(26.))
                                .px(px(8.))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.preferences.native.profile_editor = None;
                                    ui.preferences.native.profile_draft = Line::default();
                                    ui.preedit.clear();
                                    cx.notify();
                                })),
                        );
                }
                if deleting == Some(i) {
                    let del_name = name.clone();
                    let prompt = self.fmt_lang(
                        || format!("删除「{name}」？"),
                        || format!("Delete \"{name}\"?"),
                    );
                    return row()
                        .flex_none()
                        .gap(px(6.))
                        .pl(px(10.))
                        .pr(px(4.))
                        .h(px(32.))
                        .rounded(px(9.))
                        .bg(rgba((p.red << 8) | if p.light_surface() { 0x10 } else { 0x20 }))
                        .border_1()
                        .border_color(rgba((p.red << 8) | 0x77))
                        .child(text(prompt, 12., p.text).font_weight(FontWeight::MEDIUM))
                        .child(
                            danger_button(
                                ("status-delete-confirm", i),
                                self.t("确认删除", "Delete"),
                                24.,
                                8.,
                                6.,
                                11.,
                                p,
                            )
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                if remove_profile(&mut ui.prefs.appearance, i) {
                                    ui.preferences.native.active_profile =
                                        match ui.preferences.native.active_profile {
                                            Some(active) if active == i => None,
                                            Some(active) if active > i => Some(active - 1),
                                            other => other,
                                        };
                                    ui.preferences.native.confirm_delete_profile = None;
                                    ui.save();
                                    let msg = ui.fmt_lang(
                                        || format!("已删除方案「{del_name}」"),
                                        || format!("Deleted profile \"{del_name}\""),
                                    );
                                    ui.show(msg, cx);
                                    cx.notify();
                                }
                            })),
                        )
                        .child(
                            p.button(("status-delete-cancel", i), self.t("取消", "Cancel"))
                                .h(px(24.))
                                .px(px(8.))
                                .bg(rgb(p.panel))
                                .border_color(rgb(p.line))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.preferences.native.confirm_delete_profile = None;
                                    cx.notify();
                                })),
                        );
                }
                let load_name = name.clone();
                let rename_initial = name.clone();
                let tip = if is_matched {
                    self.fmt_lang(
                        || format!("{name} · {summary}（当前使用中）"),
                        || format!("{name} · {summary} (Active)"),
                    )
                } else if is_modified {
                    self.fmt_lang(
                        || format!("{name} · {summary}\n当前配置已偏离此方案，点击可恢复此方案"),
                        || format!("{name} · {summary}\nLayout modified — click to restore"),
                    )
                } else {
                    self.fmt_lang(
                        || format!("{name} · {summary}\n点击应用此方案"),
                        || format!("{name} · {summary}\nClick to apply"),
                    )
                };
                let chip_bg = if is_matched { p.active } else { p.bg };
                let chip_border = if is_matched {
                    rgb(p.accent)
                } else if is_modified {
                    rgba((p.accent << 8) | 0x88)
                } else {
                    rgb(p.line)
                };
                row()
                    .flex_none()
                    .h(px(30.))
                    .pl(px(3.))
                    .pr(px(3.))
                    .gap(px(2.))
                    .rounded(px(9.))
                    .bg(rgb(chip_bg))
                    .border_1()
                    .border_color(chip_border)
                    .child(
                        row()
                            .id(("status-load", i))
                            .h(px(24.))
                            .px(px(7.))
                            .gap(px(5.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .active(move |s| s.bg(rgb(p.pressed)))
                            .tooltip(p.tip(tip))
                            .when(is_matched, |d| d.child(icon(CHECK, 12., p.accent)))
                            .when(is_modified, |d| d.child(dot(p.accent)))
                            .child(
                                text(name, 12., if is_matched { p.text } else { p.sub })
                                    .font_weight(FontWeight::MEDIUM)
                                    .max_w(px(160.))
                                    .truncate(),
                            )
                            .when(is_modified, |d| {
                                d.child(
                                    text(self.t("已修改", "Modified"), 11., p.accent).flex_none(),
                                )
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                let already = ui.prefs.appearance.layouts.get(i)
                                    == Some(&ui.current_profile());
                                if !already {
                                    let a = &mut ui.prefs.appearance;
                                    match a.layouts[i].clone() {
                                        Profile::Claude(v) => a.claude_status = v,
                                        Profile::Agy(v) => a.agy = v,
                                        Profile::Codex(v) => a.status = v,
                                    }
                                    ui.preferences.status_row = 0;
                                    ui.preferences.status_selected = None;
                                    ui.preferences.native.review = None;
                                    ui.save();
                                }
                                ui.preferences.native.active_profile = Some(i);
                                ui.preferences.native.confirm_delete_profile = None;
                                ui.preferences.native.profile_editor = None;
                                let msg = if already {
                                    ui.fmt_lang(
                                        || format!("当前已是「{load_name}」"),
                                        || format!("Already using \"{load_name}\""),
                                    )
                                } else {
                                    ui.fmt_lang(
                                        || format!("已切换至「{load_name}」"),
                                        || format!("Switched to \"{load_name}\""),
                                    )
                                };
                                ui.show(msg, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        chip_icon_button(
                            ("status-rename", i),
                            PEN,
                            11.,
                            self.t("重命名方案", "Rename profile"),
                            p,
                        )
                        .on_click(cx.listener(move |ui, _, win, cx| {
                            if !ui.provider_writable(cx) {
                                return;
                            }
                            win.focus(&ui.focus, cx);
                            ui.preferences.searching_status = false;
                            ui.preferences.dropdown = None;
                            ui.preferences.native.status_distro_menu = false;
                            ui.preferences.native.confirm_delete_profile = None;
                            ui.preferences.native.profile_editor = Some(ProfileEditor::Rename(i));
                            ui.preferences.native.profile_draft =
                                Line::from_text(rename_initial.clone());
                            ui.preedit.clear();
                            cx.notify();
                        })),
                    )
                    .child(
                        chip_icon_button(
                            ("status-delete", i),
                            CROSS,
                            12.,
                            self.t("删除方案", "Delete profile"),
                            p,
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            if ui.provider_writable(cx) {
                                ui.preferences.native.profile_editor = None;
                                ui.preferences.native.status_distro_menu = false;
                                ui.preferences.native.confirm_delete_profile = Some(i);
                                cx.notify();
                            }
                        })),
                    )
            }));
        col()
            .flex_none()
            .gap(px(10.))
            .pt(px(12.))
            .border_t_1()
            .border_color(rgb(p.line))
            .child(header)
            .child(chips)
            .when(editing == Some(ProfileEditor::New), |d| {
                d.child(
                    row()
                        .flex_none()
                        .flex_wrap()
                        .gap(px(8.))
                        .p(px(8.))
                        .rounded_md()
                        .bg(rgb(p.bg))
                        .border_1()
                        .border_color(rgb(p.accent))
                        .child(text(self.t("方案名称", "Profile name"), 12., p.sub).flex_none())
                        .child(div().flex_1().min_w(px(160.)).max_w(px(260.)).child(
                            self.line_field(
                                &state.profile_draft,
                                self.t("输入方案名称", "Enter profile name"),
                                p,
                                cx,
                            ),
                        ))
                        .when_some(duplicate_name, |r, dup| {
                            let note = self.fmt_lang(
                                || format!("当前布局与「{dup}」相同"),
                                || format!("Same layout as \"{dup}\""),
                            );
                            r.child(text(note, 11., p.muted).flex_none())
                        })
                        .child(
                            p.primary("status-save-confirm")
                                .px(px(12.))
                                .child(self.t("保存", "Save"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.commit_profile_editor(cx);
                                })),
                        )
                        .child(
                            p.button("status-save-cancel", self.t("取消", "Cancel"))
                                .bg(rgb(p.panel))
                                .border_color(rgb(p.line))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.preferences.native.profile_editor = None;
                                    ui.preferences.native.profile_draft = Line::default();
                                    ui.preedit.clear();
                                    cx.notify();
                                })),
                        ),
                )
            })
    }

    pub(in crate::settings) fn status_target(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.current_profile().tool();
        let state = &self.preferences.native;
        let busy = state.busy;
        let selected = state.distro.is_some();
        panel(p)
            .child(
                row()
                    .gap(px(10.))
                    .flex_wrap()
                    .child(
                        text(self.t("配置环境", "Environment"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(self.env_selector(p, cx))
                    .child(row().flex_1())
                    .child(
                        p.primary("status-preview-install")
                            .h(px(32.))
                            .px(px(12.))
                            .child(if busy {
                                self.t("检查中…", "Checking…")
                            } else {
                                self.t("检查并应用", "Review & apply")
                            })
                            .when(busy, |el| el.opacity(0.55).cursor_default())
                            .when(!busy, |el| {
                                el.on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.preferences.native.status_distro_menu = false;
                                    ui.preferences.native.confirm_delete_profile = None;
                                    ui.preview_native(tool, None, false, false, cx);
                                }))
                            }),
                    )
                    .child(
                        p.button("status-remove", self.t("移除托管配置", "Remove managed"))
                            .h(px(32.))
                            .px(px(12.))
                            .bg(rgb(p.bg))
                            .border_color(rgb(p.line))
                            .text_color(rgb(p.red))
                            .when(busy, |el| el.opacity(0.45).cursor_default())
                            .when(!busy, |el| {
                                el.on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.preferences.native.status_distro_menu = false;
                                    ui.preferences.native.confirm_delete_profile = None;
                                    ui.preview_native(tool, None, false, true, cx);
                                }))
                            }),
                    ),
            )
            .child(self.target_path_strip(tool, p, cx))
            .when(selected, |e| {
                e.child(
                    row()
                        .gap(px(6.))
                        .child(icon("Info", 13., p.muted))
                        .child(text(
                            self.t(
                                "仅对所选 WSL 发行版应用；需 Python 3、WSL 互操作和已存在的配置目录。",
                                "Applies only to the selected WSL distro; requires Python 3, WSL interop and an existing config folder.",
                            ),
                            12.,
                            p.muted,
                        )),
                )
            })
            .child(self.review_row(tool, p, cx))
            .child(self.profiles_section(tool, p, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_names_stay_aligned_and_backward_compatible() -> anyhow::Result<()> {
        let mut a = Appearance::default();
        let agy_default = Profile::Agy(agy::Layout::default());
        let mut agy_custom = agy::Layout::default();
        agy_custom.mode = 1;
        let agy_custom = Profile::Agy(agy_custom);

        assert_ne!(agy_default, agy_custom);

        // Saving unnamed profile leaves layout_names empty so JSON omits it
        assert_eq!(push_profile(&mut a, agy_default.clone(), ""), 0);
        assert!(a.layout_names.is_empty());
        assert!(a.valid());
        let raw = serde_json::to_value(&a)?;
        assert!(raw.get("layout_names").is_none());

        // Saving named profile pads previous entries cleanly
        assert_eq!(
            push_profile(&mut a, agy_custom.clone(), "  日常极简\n  "),
            1
        );
        assert_eq!(a.layout_names, vec!["", "日常极简"]);
        assert!(a.valid());

        // Round-trip serialization preserves names and validates
        let reloaded: Appearance = serde_json::from_slice(&serde_json::to_vec(&a)?)?;
        assert!(reloaded.valid());
        assert_eq!(reloaded.layouts, a.layouts);
        assert_eq!(reloaded.layout_names, a.layout_names);

        // Removing first profile shifts remaining name cleanly
        assert!(remove_profile(&mut a, 0));
        assert_eq!(a.layouts.len(), 1);
        assert_eq!(a.layout_names, vec!["日常极简"]);
        assert!(a.valid());

        // Renaming to empty trims trailing empty names
        rename_profile(&mut a, 0, "   ");
        assert!(a.layout_names.is_empty());
        assert!(a.valid());

        // Old JSON without layout_names deserializes cleanly
        let legacy: Appearance = serde_json::from_value(serde_json::json!({
            "layouts": [agy_default]
        }))?;
        assert!(legacy.valid());
        assert_eq!(legacy.layouts.len(), 1);
        assert!(legacy.layout_names.is_empty());

        // Invalid control characters or out-of-bounds names are rejected
        a.layout_names = vec!["bad\nname".into()];
        assert!(!a.valid());
        a.layout_names = vec!["ok".into(), "extra".into()];
        assert!(!a.valid());
        Ok(())
    }
}
