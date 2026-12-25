use super::*;
use HookModule as M;
use HookStatus as S;
use gpui::ClipboardItem;

fn base(path: &std::path::Path, tool: Tool) -> Option<&std::path::Path> {
    if tool == Tool::Kimi {
        path.parent()
    } else {
        path.parent()?.parent()
    }
}

impl Workspace {
    pub(crate) fn review_extra_module(&mut self, tool: Tool, module: M, cx: &mut Context<Self>) {
        let Some(i) = EXTRA.iter().position(|t| *t == tool) else {
            return;
        };
        let Some(Ok(v)) = &self.preferences.native.state[i] else {
            return;
        };
        let Some((_, status)) = v.items.iter().find(|v| v.0 == module) else {
            return;
        };
        self.preview_native(tool, Some(module), true, *status == S::Installed, cx);
    }
    pub(super) fn extra_module_name(&self, m: M) -> &'static str {
        match m {
            M::Start => self.t("会话启动", "Session start"),
            M::Running => self.t("运行中", "Running"),
            M::Attention => self.t("审批生命周期", "Approval lifecycle"),
            M::Stop => self.t("任务完成", "Task completed"),
            M::Failure => self.t("执行失败", "Failure"),
            M::Subagent => self.t("子 Agent", "Subagent"),
            M::Feature => self.t("Hooks 功能", "Hooks feature"),
        }
    }

    fn set_extra_distro(&mut self, i: usize, name: Option<String>, cx: &mut Context<Self>) {
        if self.preferences.native.busy || !self.provider_writable(cx) {
            return;
        }
        self.preferences.native.distro_menu = None;
        self.preferences.native.review = None;
        self.prefs.appearance.notifications.hook_wsl[i] = name;
        self.refresh_extra_hooks(cx);
        self.save();
        cx.notify();
    }

    pub(crate) fn set_extra_hook_path(
        &mut self,
        tool: Tool,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = EXTRA.iter().position(|v| *v == tool) else {
            return;
        };
        if self.preferences.native.busy || !self.provider_writable(cx) {
            return;
        }
        let input = value.trim().trim_matches('"');
        if cfg!(windows)
            && let Some(path) = input.strip_prefix(r"\\")
        {
            let mut parts = path.splitn(3, '\\');
            if let (Some(host), Some(name), Some(tail)) = (parts.next(), parts.next(), parts.next())
                && (host.eq_ignore_ascii_case("wsl.localhost") || host.eq_ignore_ascii_case("wsl$"))
            {
                let expected = format!("/{}", tail.replace('\\', "/").trim_end_matches('/'));
                let name = name.to_owned();
                self.preferences.native.busy = true;
                cx.notify();
                cx.spawn(async move |this, cx| {
                    let found = cx
                        .background_spawn(async move {
                            let home = wsl::home(&name)?;
                            let relative =
                                base(std::path::Path::new(wsl::hook_target(tool)?), tool)?
                                    .to_str()?;
                            (format!("{home}/{relative}") == expected).then_some(name)
                        })
                        .await;
                    let _ = this.update(cx, |ui, cx| {
                        ui.preferences.native.busy = false;
                        if let Some(name) = found {
                            ui.set_extra_distro(i, Some(name), cx);
                        } else {
                            ui.show(
                                ui.t(
                                    "仅支持所选 WSL 用户的默认 CLI 目录",
                                    "Choose the default CLI folder in the WSL user's home",
                                ),
                                cx,
                            );
                        }
                    });
                })
                .detach();
                return;
            }
        }
        let dir = (!input.is_empty()).then(|| PathBuf::from(input));
        if dir
            .as_ref()
            .is_some_and(|d| !crate::local_fs::local_path(d))
        {
            self.show(
                if cfg!(windows) {
                    self.t(
                        "请选择本机绝对路径或 WSL 用户默认目录",
                        "Use an absolute local path or a WSL user default directory",
                    )
                } else {
                    self.t("请选择本机绝对路径", "Use an absolute local path")
                },
                cx,
            );
            return;
        }
        self.prefs.appearance.bridge_dirs[i] = dir;
        self.set_extra_distro(i, None, cx);
    }
    fn bridge_environment(&self, i: usize, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.preferences.native;
        let local = self.t("本机", "Local");
        let selected = self.prefs.appearance.notifications.hook_wsl[i]
            .as_ref()
            .map(|v| format!("WSL · {v}"))
            .unwrap_or(local.to_owned());
        let open = state.distro_menu == Some(i);
        col()
            .flex_none()
            .gap(px(5.))
            .child(
                row()
                    .gap(px(10.))
                    .child(text(self.t("安装环境", "Install environment"), 12., p.sub))
                    .child(
                        p.button(("hook-environment", i), "")
                            .min_w(px(160.))
                            .justify_between()
                            .child(selected)
                            .child(icon(DOWN, 14., p.sub))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.preferences.native.busy {
                                    return;
                                }
                                ui.preferences.native.distro_menu = (!open).then_some(i);
                                if !open {
                                    ui.get_distros(cx);
                                }
                                cx.notify();
                            })),
                    ),
            )
            .when(open, |d| {
                d.child(
                    col().flex_none().gap(px(3.)).children(
                        std::iter::once(local.to_string())
                            .chain(state.names.clone())
                            .enumerate()
                            .map(|(n, name)| {
                                p.button(("hook-wsl-select", n), "")
                                    .justify_start()
                                    .child(name.clone())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.set_extra_distro(i, (n != 0).then(|| name.clone()), cx)
                                    }))
                            }),
                    ),
                )
            })
    }
    fn extra_path_label(&self, id: usize, value: String, p: Theme, cx: &Context<Self>) -> Div {
        row()
            .gap(px(6.))
            .p(px(6.))
            .rounded_md()
            .bg(rgb(p.bg))
            .child(
                text(value.clone(), 12., p.sub)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                p.icon_button(("copy-bridge-extra", id), COPY)
                    .tooltip(p.tip(self.t("复制路径", "Copy path")))
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        ui.show(ui.t("已复制路径", "Copied path"), cx);
                    })),
            )
    }
    pub(crate) fn extra_hook_card(
        &self,
        i: usize,
        tool: Tool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let hint = [
            self.t(
                "桥接 Kimi Code 的会话、审批与任务状态。",
                "Bridge Kimi Code sessions, approvals and tasks.",
            ),
            self.t(
                "使用 Pi Extension 接收会话和 Agent 状态。",
                "Observe Pi sessions and agent activity with an extension.",
            ),
            self.t(
                "桥接 Grok CLI，并隔离其他工具的 Hook。",
                "Bridge Grok CLI with cross-tool hook isolation.",
            ),
            self.t(
                "只观察会话、调用与停止，不接管工具审批。",
                "Observe sessions, invocations and stops without granting permissions.",
            ),
        ][i];
        let prefs = &self.prefs.appearance.notifications;
        let state = &self.preferences.native;
        let status = state.extra_status(i);
        let panel = self.bridge_panel(tool, hint, status, p, cx);
        if !prefs.extra_open[i] {
            return panel;
        }
        if !cfg!(windows) && prefs.hook_wsl[i].is_some() {
            return panel
                .child(text(
                    self.t(
                        "此配置使用 WSL。切换到本机后才可管理 Hook。",
                        "This configuration uses WSL. Switch to local to manage hooks.",
                    ),
                    12.,
                    p.sub,
                ))
                .child(
                    p.button(("extra-local", i), self.t("切换到本机", "Switch to local"))
                        .on_click(
                            cx.listener(move |ui, _, _, cx| ui.set_extra_distro(i, None, cx)),
                        ),
                );
        }
        let file = state.state[i]
            .as_ref()
            .and_then(|v| v.as_ref().ok())
            .map(|info| info.path.clone())
            .or_else(|| self.native_path(tool, true))
            .unwrap_or_default();
        let root = base(&file, tool).unwrap_or_else(|| std::path::Path::new(""));
        let info = state.state[i].as_ref().and_then(|v| v.as_ref().ok());
        let isolated = info.is_some_and(|v| v.isolated);
        let items = info.map(|v| v.items.clone()).unwrap_or_else(|| {
            registration::modules(tool)
                .iter()
                .map(|&m| (m, status))
                .collect()
        });
        let agy = tool == Tool::Agy;
        let repair = info.and_then(|v| v.repair.as_deref());
        let can_install =
            !state.busy && (matches!(status, S::Absent | S::Partial) || repair.is_some());
        let can_remove = !state.busy && matches!(status, S::Installed | S::Partial);
        let notes = [
                self.t("使用 KIMI_CODE_HOME 或 ~/.kimi-code/config.toml，不迁移旧版 ~/.kimi。只管理本程序注册的事件，不改变凭据或启动目录。已有会话请执行 /reload。","Uses KIMI_CODE_HOME or ~/.kimi-code/config.toml. Does not migrate ~/.kimi or change credentials. Run /reload in existing sessions."),
                self.t("在扩展目录注册会话和运行事件。检测到原版 cli-manager-hook.ts 时原位修复。新会话自动加载，已有会话请执行 /reload。","Registers lifecycle events. Repairs a recognized cli-manager-hook.ts in place. Run /reload in existing sessions."),
                self.t("优先复用原版 hooks/cli-manager.json，否则写入 hooks/fardock.json。将 config.toml 的 compat.claude.hooks 与 compat.cursor.hooks 设为 false，卸载保留这两项。","Reuses hooks/cli-manager.json if present, otherwise installs hooks/fardock.json. Sets compat.claude.hooks and compat.cursor.hooks to false in config.toml. Removal preserves isolation."),
                self.t("仅管理用户级 hooks.json 中核对过的本程序和原版回调。保留其他应用配置；遇到同名冲突不覆盖。","Only manages verified current and legacy callbacks in user-level hooks.json. Other applications and conflicting entries are protected.")
            ][i];
        let install = if status == S::Conflict {
            self.t("修复冲突", "Repair conflict")
        } else if info.is_some_and(|v| v.renamed) {
            self.t("修复旧版 Hook", "Repair legacy hooks")
        } else if agy {
            self.t("安装或补全回调", "Install or repair callbacks")
        } else {
            self.t("安装 Hook", "Install hooks")
        };
        let remove = if agy {
            self.t("卸载应用回调", "Remove app callbacks")
        } else {
            self.t("删除 Hook", "Remove hooks")
        };
        let panel = panel.child(diagnostic::status(
            self,
            p,
            tool,
            state.last_callbacks[i].as_ref(),
        ));
        let panel = panel.child(if agy {
            row()
                .gap(px(7.))
                .flex_wrap()
                .child(text(self.t("观察事件", "Observed events"), 12., p.sub))
                .children(
                    ["SessionStart", "PreInvocation", "Stop"]
                        .into_iter()
                        .map(|name| p.badge(name)),
                )
        } else {
            self.hook_grid(tool, &items, p, cx)
        });
        let panel = panel.when(tool == Tool::Grok, |d| {
            let color = if isolated { p.green } else { p.accent };
            let title = self.t("跨工具 Hook 隔离", "Cross-tool hook isolation");
            let details = if isolated {
                self.t(
                    "已禁用 Claude、Cursor 兼容 Hook。",
                    "Claude and Cursor compatibility hooks are disabled.",
                )
            } else {
                self.t(
                    "尚未确认隔离。安装时会同时关闭 Claude 和 Cursor 兼容 Hook。",
                    "Not verified. Installation disables Claude and Cursor compatibility hooks.",
                )
            };
            d.child(
                col()
                    .flex_none()
                    .rounded_md()
                    .bg(rgb(p.bg))
                    .p(px(10.))
                    .gap(px(4.))
                    .child(text(title, 13., color).font_weight(FontWeight::SEMIBOLD))
                    .child(text(details, 12., p.sub)),
            )
        });
        let panel = panel
            .when(
                (!agy || !cfg!(windows)) && prefs.hook_wsl[i].is_none(),
                |d| {
                    d.child(text(self.t("配置目录", "Configuration folder"), 12., p.sub))
                        .child(
                            row()
                                .gap(px(7.))
                                .child(self.hook_path_input(tool, &root.to_string_lossy(), p, cx))
                                .child(
                                    p.button(("extra-dir", i), self.t("选择目录", "Browse"))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.pick_bridge_dir(i, cx)
                                        })),
                                )
                                .child(
                                    p.button(("extra-auto", i), self.t("恢复默认", "Reset"))
                                        .on_click(cx.listener(move |ui, _, _, cx| {
                                            ui.set_extra_hook_path(tool, String::new(), cx)
                                        })),
                                ),
                        )
                },
            )
            .when((agy && cfg!(windows)) || prefs.hook_wsl[i].is_some(), |d| {
                d.child(self.bridge_environment(i, p, cx))
            });
        let panel = panel.child(
            row()
                .gap(px(7.))
                .flex_wrap()
                .when(!agy, |d| {
                    d.child(
                        p.button(
                            ("extra-path", i),
                            if state.paths_open[i] {
                                self.t("收起配置路径", "Hide paths")
                            } else {
                                self.t("查看配置路径", "View paths")
                            },
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.preferences.native.paths_open[i] ^= true;
                            cx.notify();
                        })),
                    )
                })
                .child(
                    p.button(("extra-help", i), self.t("安装说明", "Installation notes"))
                        .child(icon(DOWN, 13., p.sub))
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.preferences.native.notes_open[i] ^= true;
                            cx.notify();
                        })),
                ),
        );
        let panel = panel
            .when(agy || state.paths_open[i], |d| {
                d.child(self.extra_path_label(i, file.display().to_string(), p, cx))
                    .when(tool == Tool::Grok, |c| {
                        c.child(self.extra_path_label(
                            4,
                            root.join("config.toml").display().to_string(),
                            p,
                            cx,
                        ))
                    })
            })
            .when(state.notes_open[i], |d| {
                d.child(
                    text(notes, 12., p.sub)
                        .p(px(10.))
                        .rounded_md()
                        .bg(rgb(p.bg)),
                )
            });
        let panel = panel.when(
            matches!(status, S::Conflict | S::Error | S::Missing | S::Unsupported),
            |d| {
                d.child(text(
                    match status {
                        S::Missing => self.t(
                            "请选择已存在且可访问的 CLI 配置根目录。",
                            "Select an existing accessible CLI root directory.",
                        ),
                        S::Conflict if repair.is_some() => self.t(
                            "Hook 已由另一个 CLI-Manager 注册。点「修复冲突」改由当前程序接收，写入前会确认并备份。",
                            "Hooks belong to another CLI-Manager. Repair the conflict to use this program. You confirm first and a backup is kept.",
                        ),
                        S::Conflict => self.t(
                            "配置格式异常，或包含手动改过的 Hook，无法自动修复。请打开配置文件核对后再检查状态。",
                            "Invalid format or manually edited hooks. Fix the configuration file, then check the status again.",
                        ),
                        _ if !cfg!(windows) => {
                            self.t("请核对配置路径和访问权限。", "Check permissions and path.")
                        }
                        _ => self.t(
                            "请核对配置路径和访问权限。WSL 需要 Python 3 和互操作支持。",
                            "Check permissions and path. WSL requires Python 3 and interop.",
                        ),
                    },
                    12.,
                    p.accent,
                ))
            },
        );
        panel.child(
            row()
                .gap(px(8.))
                .flex_wrap()
                .child(
                    p.primary(("extra-install", i))
                        .h(px(32.))
                        .child(text(install, 13., p.on_primary))
                        .when(!can_install, |d| d.opacity(0.45).cursor_default())
                        .when(can_install, |d| {
                            d.on_click(cx.listener(move |ui, _, _, cx| {
                                ui.preview_native(tool, None, true, false, cx)
                            }))
                        }),
                )
                .child(
                    p.button(("extra-remove", i), remove)
                        .text_color(rgb(p.red))
                        .when(!can_remove, |d| d.opacity(0.45).cursor_default())
                        .when(can_remove, |d| {
                            d.on_click(cx.listener(move |ui, _, _, cx| {
                                ui.preview_native(tool, None, true, true, cx)
                            }))
                        }),
                )
                .child(row().flex_1())
                .child(
                    p.button(("extra-refresh", i), self.t("检查状态", "Check status"))
                        .child(icon(REFRESH, 13., p.sub))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if !ui.preferences.native.busy {
                                ui.preferences.native.review = None;
                                ui.refresh_extra_hooks(cx);
                                cx.notify();
                            }
                        })),
                ),
        )
    }
}
