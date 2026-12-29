//! 配置目录的无内容预览。切 Home 不自动授权读取另一个账号的历史记录。
use super::{Surface, Tool, Workspace};
use crate::{
    find::Line,
    model::cli_home::{config_dir, history_dir, readable, valid_parent},
    style::*,
};
use gpui::{
    Context, Div, FontWeight, MouseButton, MouseDownEvent, PathPromptOptions, prelude::*, px, rgb,
};
use std::path::PathBuf;

pub(super) struct Preview {
    parent: Option<PathBuf>,
    config: PathBuf,
    history: PathBuf,
    config_ok: bool,
    history_ok: bool,
    wsl: bool,
    files: Vec<(&'static str, bool)>,
}

impl Preview {
    fn inspect(tool: Tool, parent: Option<PathBuf>) -> Option<Self> {
        if parent.as_deref().is_some_and(|path| !valid_parent(path)) {
            return None;
        }
        let config = config_dir(tool, parent.as_deref())?;
        let history = history_dir(tool, parent.as_deref())?;
        let names: &[&str] = match tool {
            Tool::Codex => &["config.toml", "auth.json", "hooks.json"],
            Tool::Claude => &["settings.json"],
            _ => return None,
        };
        // 发行版内的 Home 只供该发行版中的 CLI 使用，本机启动仍按 readable 拒绝。
        let wsl = parent
            .as_deref()
            .is_some_and(|path| crate::wsl::unc(path).is_some());
        let folder = |path: &std::path::Path| {
            if wsl {
                crate::wsl::metadata(path).is_some_and(|meta| meta.is_dir())
            } else {
                readable(path)
            }
        };
        let config_ok = folder(&config);
        // 只检查路径类型；不打开认证文件或解析正文。
        let files = names
            .iter()
            .map(|&name| {
                let present = config_ok
                    && crate::local_fs::local_drive_metadata(&config.join(name))
                        .or_else(|| crate::wsl::metadata(&config.join(name)))
                        .is_some_and(|m| m.is_file());
                (name, present)
            })
            .collect();
        Some(Self {
            parent,
            files,
            config_ok,
            history_ok: folder(&history),
            wsl,
            config,
            history,
        })
    }
}

#[derive(Clone, Copy)]
enum Action {
    Preview,
    Save,
    Adopt,
}

impl Workspace {
    pub(super) fn inspect_provider_home(&mut self, cx: &mut Context<Self>) {
        let home = self
            .prefs
            .session_sources
            .home(self.provider_tool)
            .map(ToOwned::to_owned);
        self.home_action(home, Action::Preview, cx);
    }

    fn home_action(&mut self, parent: Option<PathBuf>, action: Action, cx: &mut Context<Self>) {
        if !self.in_catalog() || self.catalog.surface != Surface::Home {
            return;
        }
        let tool = self.provider_tool;
        self.end_home_input();
        self.catalog.home_path = Line::from_text(
            parent
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        );
        self.catalog.home = None;
        self.catalog.home_epoch += 1;
        let epoch = self.catalog.home_epoch;
        self.catalog.checking = true;
        self.catalog.home_error = None;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { Preview::inspect(tool, parent) })
                .await;
            let _ = view.update(cx, |ui, cx| {
                if ui.catalog.home_epoch != epoch
                    || !ui.in_catalog()
                    || ui.catalog.surface != Surface::Home
                    || ui.provider_tool != tool
                {
                    return;
                }
                ui.catalog.checking = false;
                cx.notify();
                let Some(preview) = result else {
                    ui.catalog.home_error = Some(ui.t(
                        "请选择本机父目录，不能直接选 .codex 或 .claude",
                        "Select the local parent, not .codex or .claude.",
                    ));
                    return;
                };
                let sources = &ui.prefs.session_sources;
                let saved = sources.home(tool) == preview.parent.as_deref();
                let can_save = preview.config_ok || preview.parent.is_none();
                let can_adopt = saved && preview.history_ok && !preview.wsl;
                ui.catalog.home = Some(preview);
                match action {
                    Action::Preview => return,
                    Action::Save if !can_save || saved => return,
                    Action::Adopt if !can_adopt => return,
                    _ => {}
                }
                if ui.agents.setup_busy {
                    ui.catalog.home_error = Some(ui.t(
                        "Hook 操作尚未结束，请稍后再试",
                        "A hook operation is in progress. Retry when it finishes.",
                    ));
                    return;
                }
                if !ui.provider_writable(cx) {
                    return;
                }
                let Some(preview) = ui.catalog.home.as_ref() else {
                    return;
                };
                ui.agents.forget_source(tool);
                let notice = match action {
                    Action::Save => {
                        let wsl = preview.wsl;
                        ui.prefs
                            .session_sources
                            .set_home(tool, preview.parent.clone());
                        if wsl {
                            ui.t(
                                "Home 已保存，只供此 WSL 发行版内的项目使用。启动本机项目前请恢复自动。",
                                "Home saved for projects in this WSL distribution. Restore Automatic before launching local projects.",
                            )
                        } else {
                        ui.t(
                            "Home 已保存，重开 CLI 生效。历史来源未改动。",
                            "Home saved for new launches. History source unchanged.",
                        )
                        }
                    }
                    Action::Adopt => {
                        ui.prefs
                            .session_sources
                            .set(tool, Some(preview.history.clone()));
                        ui.t(
                            "已采用此历史来源。请单独核对 Hook 并重开 CLI。",
                            "Source selected. Review hooks separately and relaunch the CLI.",
                        )
                    }
                    Action::Preview => return,
                };
                ui.save_provider_change(notice.into(), cx);
                ui.refresh_primary_hooks(cx);
            });
        })
        .detach();
    }

    fn end_home_input(&mut self) {
        self.catalog.editing_home = false;
        self.preedit.clear();
        self.cursor = None;
    }

    fn preview_manual_home(&mut self, cx: &mut Context<Self>) {
        let path = self.catalog.home_path.query.trim().trim_matches('"');
        self.home_action(Some(PathBuf::from(path)), Action::Preview, cx);
    }

    pub(super) fn home_path_key(&mut self, key: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let name = key.key.as_str();
        let ctrl = key.modifiers.control;
        match name {
            "enter" => self.preview_manual_home(cx),
            "escape" => self.inspect_provider_home(cx),
            "tab" => self.end_home_input(),
            "a" if ctrl => self.catalog.home_path.select_all(),
            "v" if ctrl => self.paste(cx),
            "c" if ctrl && self.catalog.home_path.selected() => cx.write_to_clipboard(
                gpui::ClipboardItem::new_string(self.catalog.home_path.selected_text().to_owned()),
            ),
            "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                self.catalog.home_path.edit(name);
                if matches!(name, "backspace" | "delete") {
                    self.catalog.home = None;
                    self.catalog.home_error = None;
                }
            }
            _ => return ctrl,
        }
        cx.notify();
        true
    }

    fn home_path_field(&self, p: Theme, cx: &Context<Self>) -> Div {
        let hint = self.t(
            "输入或选择工具配置的父目录",
            "Enter or select a parent folder",
        );
        let path = &self.catalog.home_path;
        let mut field = row().flex_1().min_w_0().h(px(32.));
        if self.catalog.editing_home {
            field = field
                .child(self.line_field(path, hint, p, cx).bg(rgb(p.bg)))
                .on_mouse_down_out(cx.listener(|ui, _, _, cx| {
                    ui.end_home_input();
                    cx.notify();
                }));
        } else {
            let empty = path.query.is_empty();
            field = field.child(
                row()
                    .id("manual-home-field")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .border_1()
                    .border_color(rgb(p.line))
                    .rounded_md()
                    .px(px(10.))
                    .bg(rgb(p.bg))
                    .child(
                        text(
                            if empty { hint } else { &path.query },
                            13.,
                            if empty { p.muted } else { p.text },
                        )
                        .truncate(),
                    )
                    .when(!self.catalog.checking, |el| {
                        el.cursor_text()
                            .hover(move |s| s.border_color(rgb(p.muted)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|ui, e: &MouseDownEvent, window, cx| {
                                    window.focus(&ui.focus, cx);
                                    ui.catalog.home_path.press(e.position);
                                    ui.catalog.editing_home = true;
                                    cx.notify();
                                }),
                            )
                    }),
            );
        }
        let enabled = !self.catalog.checking && !path.query.trim().is_empty();
        row()
            .gap(px(8.))
            .child(field)
            .child(
                p.icon_button("home-picker", FOLDER)
                    .tooltip(p.tip(self.t("选择父目录", "Choose parent folder")))
                    .on_click(cx.listener(|ui, _, _, cx| ui.choose_provider_home(cx))),
            )
            .child(
                p.button("preview-home", self.t("检查路径", "Check path"))
                    .when(!enabled, |el| el.opacity(0.45))
                    .when(enabled, |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| ui.preview_manual_home(cx)))
                    }),
            )
            .child(
                p.button("home-auto", self.t("恢复自动", "Automatic"))
                    .on_click(
                        cx.listener(|ui, _, _, cx| ui.home_action(None, Action::Preview, cx)),
                    ),
            )
    }

    fn choose_provider_home(&mut self, cx: &mut Context<Self>) {
        if self.picking || self.catalog.checking {
            return;
        }
        let epoch = self.catalog.home_epoch;
        let tool = self.provider_tool;
        self.picking = true;
        let result = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.t(
                    "选择 .codex 或 .claude 的父目录",
                    "Select the parent of .codex or .claude",
                )
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let picked = result.await;
            let _ = view.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if ui.catalog.home_epoch != epoch || ui.provider_tool != tool {
                    return;
                }
                match picked {
                    Ok(Ok(Some(mut files))) if files.len() == 1 => {
                        ui.home_action(files.pop(), Action::Preview, cx)
                    }
                    Ok(Ok(_)) => {}
                    _ => {
                        ui.catalog.home_error =
                            Some(ui.t("打开目录选择器失败", "Could not open folder picker"))
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn provider_home(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.provider_tool;
        let description=self.t(
            "选择可信的父目录。保存 Home 只影响新启动的 CLI；历史来源和全局配置单独操作。",
            "Choose a trusted parent. Saving Home affects new launches only. History and global writes are separate.",
        );
        let mut panel = super::details::card(p)
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(FOLDER, 18., p.accent))
                    .child(text("CLI Home", 15., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(
                        p.badge(if self.catalog.home.as_ref().is_some_and(|view| view.wsl) {
                            "WSL"
                        } else {
                            self.t("本机", "Local")
                        }),
                    )
                    .child(gpui::div().flex_1())
                    .child(
                        p.button("jump-global", "")
                            .child(icon("Globe", 14., p.sub))
                            .child(self.t("全局供应商", "Global provider"))
                            .child(icon("ChevronDown", 13., p.muted))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.catalog.home_scroll.scroll_to_bottom();
                                cx.notify();
                            })),
                    )
                    .child(
                        p.icon_button("reload-home", REFRESH)
                            .tooltip(
                                p.tip(self.t("还原为已保存的 Home 并刷新", "Reload saved Home")),
                            )
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.inspect_provider_home(cx);
                                ui.scan_global(cx);
                            })),
                    ),
            )
            .child(text(description, 12., p.sub).line_height(px(19.)))
            .child(self.home_path_field(p, cx));
        if let Some(error) = self.catalog.home_error {
            panel = panel.child(text(error, 12., p.red));
        }
        if self.catalog.checking {
            panel = panel.child(text(
                self.t("正在检查目录…", "Checking folders…"),
                13.,
                p.muted,
            ));
        } else if let Some(view) = self.catalog.home.as_ref() {
            let saved = self.prefs.session_sources.home(tool) == view.parent.as_deref();
            let adopted = self.prefs.session_sources.get(tool) == Some(&view.history);
            let mode = if view.parent.is_some() {
                self.t("手动选择", "Manual")
            } else {
                self.t("自动解析", "Automatic")
            };
            let mut paths = col()
                .gap(px(10.))
                .p(px(14.))
                .rounded_lg()
                .bg(rgb(p.rail))
                .child(
                    row().gap(px(9.)).child(text(mode, 13., p.text)).child(
                        p.badge(if saved {
                            self.t("当前 Home", "Current Home")
                        } else {
                            self.t("待保存预览", "Unsaved preview")
                        })
                        .text_color(rgb(p.accent)),
                    ),
                );
            let config = if tool == Tool::Codex {
                "CODEX_HOME"
            } else {
                "CLAUDE_CONFIG_DIR"
            };
            for (title, path, ok) in [
                (config, &view.config, view.config_ok),
                (
                    self.t("历史目录", "History"),
                    &view.history,
                    view.history_ok,
                ),
            ] {
                let full = path.display().to_string();
                paths = paths.child(
                    col()
                        .gap(px(4.))
                        .child(
                            row()
                                .gap(px(7.))
                                .child(dot(if ok { p.green } else { p.muted }))
                                .child(text(title, 12., p.sub))
                                .when(!ok, |el| {
                                    el.child(text(
                                        self.t("不存在或不可读", "Missing or unreadable"),
                                        11.,
                                        p.red,
                                    ))
                                }),
                        )
                        .child(
                            text(full.clone(), 13., p.text)
                                .truncate()
                                .id(title)
                                .tooltip(p.tip(full)),
                        ),
                );
            }
            let files = row()
                .flex_wrap()
                .gap(px(8.))
                .children(view.files.iter().map(|&(name, exists)| {
                    let state = if exists {
                        self.t("已存在", "Present")
                    } else {
                        self.t("未检测到", "Not detected")
                    };
                    row()
                        .id(name)
                        .gap(px(5.))
                        .child(icon(FILE, 13., if exists { p.green } else { p.muted }))
                        .child(text(name, 12., p.sub))
                        .tooltip(p.tip(format!("{state} · {}", view.config.join(name).display())))
                }));
            panel = panel.child(paths.child(files));
            if !saved {
                let enabled = view.parent.is_none() || view.config_ok;
                panel = panel.child(
                    row().gap(px(8.)).child(
                        p.primary("home-save")
                            .child(self.t("保存 Home", "Save Home"))
                            .when(!enabled, |el| el.opacity(0.45))
                            .when(enabled, |el| {
                                el.on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(draft) = &ui.catalog.home {
                                        ui.home_action(draft.parent.clone(), Action::Save, cx);
                                    }
                                }))
                            }),
                    ),
                );
            } else {
                // WSL 历史按发行版在“历史来源”中管理，不占用本机来源。
                let can_adopt = !adopted && view.history_ok && !view.wsl;
                panel = panel.child(
                    row()
                        .gap(px(10.))
                        .child(
                            p.button(
                                "adopt-provider-home",
                                if adopted {
                                    self.t("已采用此历史来源", "History selected")
                                } else {
                                    self.t("采用此历史来源", "Use for history")
                                },
                            )
                            .when(!can_adopt, |el| el.opacity(0.5))
                            .when(can_adopt, |el| {
                                el.on_click(cx.listener(|ui, _, _, cx| {
                                    if let Some(draft) = &ui.catalog.home {
                                        ui.home_action(draft.parent.clone(), Action::Adopt, cx);
                                    }
                                }))
                            }),
                        )
                        .child(
                            p.button("home-history", self.t("历史会话", "History"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.open_history_sources(cx))),
                        )
                        .child(p.button("home-hooks", "Hook").on_click(cx.listener(
                            |ui, _, _, cx| {
                                ui.reset_input();
                                ui.section = crate::settings::Section::Hooks;
                                cx.notify();
                            },
                        ))),
                );
            }
        }
        col().min_h_0().flex_1().child(
            col()
                .id("provider-home-panel")
                .track_scroll(&self.catalog.home_scroll)
                .min_h_0()
                .flex_1()
                .overflow_y_scroll()
                .gap(px(12.))
                .child(panel.flex_none())
                .child(self.global_panel(
                    self.catalog.home.as_ref().is_some_and(|view| {
                        !self.catalog.editing_home
                            && view.parent.as_deref() == self.prefs.session_sources.home(tool)
                            && self.catalog.home_path.query
                                == view
                                    .parent
                                    .as_ref()
                                    .map(|p| p.display().to_string())
                                    .unwrap_or_default()
                    }),
                    p,
                    cx,
                )),
        )
    }
}
