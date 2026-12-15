use super::{fields::Field, *};
use gpui::PathPromptOptions;
use std::path::{Path, PathBuf};

impl Workspace {
    pub(in crate::settings) fn scan_shells(&mut self, cx: &mut Context<Self>) {
        let project = self.project_dir().map(ToOwned::to_owned);
        let custom = self.prefs.custom_shells.clone();
        let lang = self.lang();
        let request = Arc::new(());
        let token = Arc::downgrade(&request);
        self.preferences.terminal_edit.scanning = Some(request);
        let task = cx.background_spawn(async move {
            let path = project.clone().or_else(|| std::env::current_dir().ok())?;
            let builtins = crate::terminal::available_shells(&path);
            let mut result: Vec<_> = Tool::SHELLS.into_iter().zip(builtins).collect();
            for item in custom {
                let found =
                    crate::terminal::check_shell_file(project.as_deref(), &item.path, lang).is_ok();
                result.push((Tool::CustomShell(item.id), found));
            }
            Some(result)
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                if token.upgrade().is_none() {
                    return;
                }
                ui.preferences.terminal_edit.scanning = None;
                if let Some(list) = result {
                    ui.preferences.terminal_edit.shells = list;
                } else {
                    ui.show(
                        ui.t(
                            "读取本机路径失败，请重试",
                            "Local paths unavailable. Try again.",
                        ),
                        cx,
                    );
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn pick_shell(&mut self, cx: &mut Context<Self>) {
        if self.picking || self.preferences.terminal_edit.checking.is_some() {
            return;
        }
        self.picking = true;
        let request = Arc::new(());
        let token = Arc::downgrade(&request);
        self.preferences.terminal_edit.checking = Some(request);
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                self.t("选择 Shell 程序 (.exe)", "Choose shell (.exe)")
                    .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                if token.upgrade().is_none() {
                    return;
                }
                let edit = &mut ui.preferences.terminal_edit;
                edit.checking = None;
                match result {
                    Ok(Ok(Some(paths))) if !paths.is_empty() => {
                        let file = &paths[0];
                        edit.shell_error = None;
                        edit.shell_path = Line::from_text(file.display().to_string());
                        if edit.shell_name.query.trim().is_empty()
                            && let Some(name) = file.file_stem()
                        {
                            edit.shell_name = Line::from_text(name.to_string_lossy().into_owned());
                        }
                    }
                    Ok(Ok(_)) => {}
                    _ => ui.show(ui.t("无法打开选择器", "Picker unavailable"), cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn submit_shell(&mut self, cx: &mut Context<Self>) {
        if self.preferences.terminal_edit.checking.is_some() || !self.provider_writable(cx) {
            return;
        }
        let project = self.project_dir().map(ToOwned::to_owned);
        let lang = self.lang();
        let edit = &mut self.preferences.terminal_edit;
        let name = edit.shell_name.query.trim().to_owned();
        let program = PathBuf::from(edit.shell_path.query.trim());
        edit.shell_error = None;
        if let Err(msg) = self.prefs.check_shell(&name, &program) {
            edit.shell_error = Some(msg.into());
            cx.notify();
            return;
        }
        let request = Arc::new(());
        let token = Arc::downgrade(&request);
        edit.checking = Some(request);
        let check = cx.background_spawn(async move {
            let result = crate::terminal::check_shell_file(project.as_deref(), &program, lang);
            (program, result)
        });
        cx.spawn(async move |this, cx| {
            let (program, result) = check.await;
            let _ = this.update(cx, |ui, cx| {
                if token.upgrade().is_none() {
                    return;
                }
                let edit = &mut ui.preferences.terminal_edit;
                edit.checking = None;
                cx.notify();
                if edit.shell_name.query.trim() != name
                    || Path::new(edit.shell_path.query.trim()) != program
                {
                    return;
                }
                if let Err(error) = result {
                    edit.shell_error = Some(error.to_string());
                    return;
                }
                if !ui.provider_writable(cx) {
                    return;
                }
                match ui.prefs.add_custom_shell(name, program) {
                    Ok(tool) => {
                        let edit = &mut ui.preferences.terminal_edit;
                        edit.shell_name = Line::default();
                        edit.shell_path = Line::default();
                        edit.shells.push((tool, true));
                        if edit.scanning.is_some() {
                            ui.scan_shells(cx);
                        }
                        ui.save_provider_change(ui.t("已添加 Shell", "Shell added").into(), cx);
                    }
                    Err(msg) => ui.preferences.terminal_edit.shell_error = Some(msg.into()),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn remove_custom_shell(&mut self, tool: Tool, confirm: bool, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let edit = &mut self.preferences.terminal_edit;
        if self.prefs.shell_bound(tool) || self.tabs.iter().any(|tab| tab.tool == tool) {
            edit.removing = None;
            self.show(
                self.t(
                    "请先切换默认或项目 Shell，并关闭相关标签",
                    "Change default or project shell and close related tabs first",
                ),
                cx,
            );
            return;
        }
        if !confirm {
            edit.removing = Some(tool);
            cx.notify();
            return;
        }
        if edit.removing.take() == Some(tool) && self.prefs.remove_shell(tool) {
            edit.shells.retain(|(t, _)| *t != tool);
            self.save_provider_change(
                self.t("已移除 Shell 配置", "Shell profile removed").into(),
                cx,
            );
        }
    }

    fn shell_row(&self, index: usize, tool: Tool, p: Theme, cx: &Context<Self>) -> Div {
        let edit = &self.preferences.terminal_edit;
        let custom = self.prefs.custom_shell(tool);
        let enabled = self.prefs.shell_enabled(tool);
        let selected = self.prefs.shell == tool;
        let bound = self.prefs.shell_bound(tool);
        let found = edit
            .shells
            .iter()
            .find(|(t, _)| *t == tool)
            .map(|(_, v)| *v);
        let label = self.prefs.tool_label(tool).to_owned();
        let hint = if bound {
            self.t(
                "请先修改默认或项目 Shell",
                "Change default or project shell first",
            )
        } else if enabled {
            self.t("停用，不影响已打开的会话", "Disable for new sessions only")
        } else {
            self.t("启用", "Enable")
        };
        let toggle = self
            .switch_view(("shell-enabled", index), enabled, p)
            .flex_none()
            .tooltip(p.tip(hint))
            .on_click(cx.listener(move |ui, _, _, cx| {
                if bound {
                    ui.show(hint, cx);
                } else if ui.provider_writable(cx) && ui.prefs.set_shell_enabled(tool, !enabled) {
                    ui.save();
                    cx.notify();
                }
            }));
        let line =
            row()
                .gap(px(10.))
                .py(px(9.))
                .min_h(px(47.))
                .child(tool_icon(tool, p))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .gap(px(3.))
                        .child(text(label, 13., if enabled { p.text } else { p.muted }).truncate())
                        .when_some(custom, |el, shell| {
                            let path = shell.path.display().to_string();
                            el.child(
                                div()
                                    .id(("shell-location", index))
                                    .tooltip(p.tip(path.clone()))
                                    .child(text(path, 12., p.muted).truncate()),
                            )
                        }),
                )
                .when_some(found, |el, ok| {
                    el.child(text(
                        if ok {
                            self.t("可用", "Found")
                        } else {
                            self.t("不可用", "Unavailable")
                        },
                        12.,
                        if ok { p.green } else { p.muted },
                    ))
                })
                .when(selected, |el| {
                    el.child(p.badge(self.t("当前默认", "Default")))
                })
                .when(!selected && enabled && found != Some(false), |el| {
                    el.child(
                        p.button(("default-type", index), self.t("设为默认", "Set default"))
                            .h(px(27.))
                            .text_size(px(12.))
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.choose_default_shell(tool, cx)),
                            ),
                    )
                })
                .when(custom.is_some(), |el| {
                    el.child(
                        p.icon_button(("remove-shell", index), TRASH)
                            .tooltip(p.tip(self.t("移除配置", "Remove profile")))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.remove_custom_shell(tool, false, cx)
                            })),
                    )
                })
                .child(toggle.when(bound, |el| el.opacity(0.55).cursor_default()));
        col()
            .flex_none()
            .border_b_1()
            .border_color(rgb(p.line))
            .child(line)
            .when(edit.removing == Some(tool), |el| {
                el.child(
                    row()
                        .gap(px(8.))
                        .pb(px(9.))
                        .child(
                            text(
                                self.t(
                                    "一并移除相关启动记录，不删除程序。",
                                    "Also remove launch history, not the executable.",
                                ),
                                12.,
                                p.sub,
                            )
                            .flex_1(),
                        )
                        .child(
                            p.button("cancel-remove-shell", self.t("取消", "Cancel"))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    ui.preferences.terminal_edit.removing = None;
                                    cx.notify();
                                })),
                        )
                        .child(
                            p.button("confirm-remove-shell", self.t("确认移除", "Remove"))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    ui.remove_custom_shell(tool, true, cx)
                                })),
                        ),
                )
            })
    }

    pub(super) fn shell_choices(&self, p: Theme, cx: &Context<Self>) -> Div {
        let edit = &self.preferences.terminal_edit;
        let busy = edit.scanning.is_some();
        let pending = edit.checking.is_some();
        let scan_label = if busy {
            self.t("扫描中…", "Scanning…")
        } else {
            self.t("重新扫描", "Rescan")
        };
        let heading = self.term_row(
            self.t("本机 Shell", "Local shells"),
            self.t(
                "扫描只检查程序，不启动会话。停用后从新建和项目菜单隐藏。",
                "Scan checks files only. Disabled shells disappear from new sessions and project menus.",
            ),
            p,
        ).child(
            p.button("scan-shells", scan_label)
                .child(icon(REFRESH, 14., p.sub))
                .when(!busy, |el| el.on_click(cx.listener(|ui, _, _, cx| ui.scan_shells(cx))))
        );
        let name = self.entry(
            Field::ShellName,
            edit.shell_name.query.clone(),
            self.t("显示名称", "Display name"),
            p,
            cx,
        );
        let path = self.entry(
            Field::ShellPath,
            edit.shell_path.query.clone(),
            self.t("程序路径 (.exe)", "Executable path (.exe)"),
            p,
            cx,
        );
        let browse = p
            .icon_button("browse-shell", FOLDER)
            .tooltip(p.tip(self.t("选择程序", "Browse")))
            .when(!pending, |el| {
                el.on_click(cx.listener(|ui, _, _, cx| ui.pick_shell(cx)))
            });
        let add_label = if pending {
            self.t("检查中…", "Checking…")
        } else {
            self.t("添加", "Add")
        };
        let add = p.button("add-shell", add_label).when(!pending, |el| {
            el.on_click(cx.listener(|ui, _, _, cx| ui.submit_shell(cx)))
        });
        let form = col()
            .gap(px(9.))
            .py(px(14.))
            .flex_none()
            .child(
                text(self.t("添加自定义 Shell", "Add custom shell"), 13., p.text)
                    .font_weight(FontWeight::MEDIUM),
            )
            .child(text(
                self.t(
                    "仅选择可信的本机 .exe 程序，路径无需引号，不附加启动参数。",
                    "Choose a trusted local .exe without quotes or command-line arguments.",
                ),
                12.,
                p.muted,
            ))
            .child(row().child(name))
            .child(row().gap(px(8.)).child(path).child(browse).child(add))
            .when_some(edit.shell_error.as_ref(), |el, message| {
                el.child(text(message, 12., p.red))
            });
        col()
            .child(heading)
            .children(
                self.prefs
                    .all_shells()
                    .enumerate()
                    .map(|(i, tool)| self.shell_row(i, tool, p, cx)),
            )
            .child(form)
    }
}
