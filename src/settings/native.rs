//! Local CLI configuration is separate from the transient launch overrides.
mod cards;
mod config;
mod registration;
pub(crate) mod wsl;
use super::{
    Appearance,
    statusline::{CODEX_FIELDS, ClaudeStatus, agy},
};
use crate::settings::{HookModule, HookStatus};
use crate::subagents::bridge::diagnostic;
use crate::{model::Tool, style::*, workspace::Workspace};
use config::Action;
pub(crate) use config::Review;
use gpui::{Div, FontWeight, PathPromptOptions, prelude::*, px, rgb};
use registration::Selection;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) const EXTRA: [Tool; 5] = [Tool::Kimi, Tool::Pi, Tool::Grok, Tool::Agy, Tool::OpenCode];

#[cfg(test)]
pub(crate) fn test_registration(tool: Tool, exe: &str) -> Vec<u8> {
    registration::plan(
        tool,
        b"",
        exe,
        Selection {
            module: None,
            remove: false,
        },
    )
    .expect("fresh native hook registration")
    .after
}

// Derive the only supported rename from the running program, never from a command
// in a user file. Preserve the exact separator used by Windows or wslpath.
pub(crate) fn previous_hook_program(exe: &str) -> Option<String> {
    if !cfg!(windows) {
        return None;
    }
    let dir = exe.strip_suffix("cli-manager.exe")?;
    (dir.ends_with(['/', '\\'])
        && (exe.starts_with('/') || std::path::Path::new(exe).is_absolute()))
    .then(|| format!("{dir}fardock.exe"))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Profile {
    Claude(ClaudeStatus),
    Codex(Vec<(usize, bool)>),
    Agy(agy::Layout),
}
impl Profile {
    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Claude(v) => v.valid(),
            Self::Agy(v) => v.valid(),
            Self::Codex(v) => {
                v.len() == CODEX_FIELDS.len()
                    && v.iter().any(|v| v.1)
                    && (0..v.len()).all(|id| v.iter().any(|x| x.0 == id))
            }
        }
    }
    fn tool(&self) -> Tool {
        match self {
            Self::Claude(_) => Tool::Claude,
            Self::Codex(_) => Tool::Codex,
            Self::Agy(_) => Tool::Agy,
        }
    }
}
#[derive(Default)]
pub(crate) struct Controls {
    distro: Option<String>,
    names: Vec<String>,
    busy: bool,
    review: Option<Review>,
    state: [Option<Result<config::Overview, HookStatus>>; 5],
    last_callbacks: [Option<diagnostic::Snapshot>; 5],
    paths_open: [bool; 5],
    notes_open: [bool; 5],
    distro_menu: Option<usize>,
    hook_revision: u64,
}
impl Controls {
    pub(crate) fn extra_status(&self, index: usize) -> HookStatus {
        match &self.state[index] {
            None => HookStatus::Checking,
            Some(Ok(state)) => state.status,
            Some(Err(s)) => *s,
        }
    }
    pub(super) fn clear_review(&mut self) {
        self.review = None;
    }
}
// Only the program is interpolated. Arguments are fixed event names or encoded
// layouts. Keep Windows and WSL command strings stable for owner checks.
fn quoted_program(exe: &str) -> String {
    if cfg!(target_os = "macos") && exe.starts_with('/') {
        format!("'{}'", exe.replace('\'', "'\\''"))
    } else {
        format!("\"{exe}\"")
    }
}

fn panel(p: Theme) -> Div {
    col()
        .flex_none()
        .p(px(16.))
        .rounded_lg()
        .gap(px(12.))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.panel))
}
impl Workspace {
    fn current_profile(&self) -> Profile {
        let a = &self.prefs.appearance;
        if self.preferences.editing_agy {
            Profile::Agy(a.agy.clone())
        } else if self.preferences.editing_codex {
            Profile::Codex(a.status.clone())
        } else {
            Profile::Claude(a.claude_status.clone())
        }
    }
    fn native_path(&self, tool: Tool, hook: bool) -> Option<PathBuf> {
        if hook {
            let i = EXTRA.iter().position(|v| *v == tool)?;
            if self.prefs.appearance.notifications.hook_wsl[i].is_some() {
                if !cfg!(windows) {
                    return None;
                }
                return Some(PathBuf::from("~").join(wsl::hook_target(tool)?));
            }
            let base = self.prefs.appearance.bridge_dirs[i].clone().or_else(|| {
                if tool == Tool::OpenCode
                    && let Some(root) = std::env::var_os("XDG_CONFIG_HOME")
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute())
                {
                    return Some(root.join("opencode"));
                }
                if let Some(var) = match tool {
                    Tool::Kimi => Some("KIMI_CODE_HOME"),
                    Tool::Pi => Some("PI_CODING_AGENT_DIR"),
                    Tool::Grok => Some("GROK_HOME"),
                    _ => None,
                } && let Some(path) = std::env::var_os(var).filter(|v| !v.is_empty())
                {
                    return Some(PathBuf::from(path));
                }
                Some(dirs::home_dir()?.join(
                    [
                        ".kimi-code",
                        ".pi/agent",
                        ".grok",
                        ".gemini",
                        ".config/opencode",
                    ][i],
                ))
            })?;
            return Some(base.join(
                [
                    "config.toml",
                    "extensions/fardock.ts",
                    "hooks/fardock.json",
                    "config/hooks.json",
                    "plugins/fardock.js",
                ][i],
            ));
        }
        if self.preferences.native.distro.is_some() {
            return Some(PathBuf::from("~").join(wsl::target(tool)?));
        }
        if tool == Tool::Agy {
            return Some(
                self.prefs.appearance.bridge_dirs[3]
                    .clone()
                    .or_else(|| Some(dirs::home_dir()?.join(".gemini")))?
                    .join("antigravity-cli/settings.json"),
            );
        }
        let dir = crate::model::cli_home::config_dir(tool, self.prefs.session_sources.home(tool))?;
        Some(dir.join(if tool == Tool::Claude {
            "settings.json"
        } else {
            "config.toml"
        }))
    }
    pub(crate) fn refresh_extra_hooks(&mut self, cx: &mut Context<Self>) {
        let enabled = self.prefs.appearance.notifications.extra;
        let inspect_all =
            self.page == crate::workspace::Page::Settings && self.section == super::Section::Hooks;
        self.preferences.native.hook_revision += 1;
        let revision = self.preferences.native.hook_revision;
        if !inspect_all && !enabled.iter().any(|v| *v) {
            return;
        }
        let paths = EXTRA.map(|t| self.native_path(t, true));
        self.preferences.native.state = Default::default();
        let original = paths.clone();
        let distros = self.prefs.appearance.notifications.hook_wsl.clone();
        cx.spawn(async move |this, cx| {
            let (state, callbacks) = cx
                .background_spawn(async move {
                    let state = std::array::from_fn(|i| {
                        if !inspect_all && !enabled[i] {
                            return None;
                        }
                        Some(
                            paths[i]
                                .clone()
                                .ok_or(HookStatus::Missing)
                                .and_then(|path| {
                                    Review::inspect(EXTRA[i], path, distros[i].clone())
                                }),
                        )
                    });
                    let callbacks = inspect_all.then(|| EXTRA.map(diagnostic::latest));
                    (state, callbacks)
                })
                .await;
            let _ = this.update(cx, |ui, cx| {
                if ui.preferences.native.hook_revision == revision
                    && EXTRA.map(|t| ui.native_path(t, true)) == original
                {
                    ui.preferences.native.state = state;
                    if let Some(callbacks) = callbacks {
                        ui.preferences.native.last_callbacks = callbacks;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn preview_native(
        &mut self,
        tool: Tool,
        module: Option<HookModule>,
        hook: bool,
        remove: bool,
        cx: &mut Context<Self>,
    ) {
        if self.preferences.native.busy || !self.provider_writable(cx) {
            return;
        }
        if hook
            && !remove
            && std::env::current_exe()
                .is_ok_and(|path| crate::subagents::hook_compat::transient(&path))
        {
            self.show(self.t("请先将 CLI-Manager 拖到「应用程序」并从那里重新打开，再安装或修复 Hook。","Move CLI-Manager to Applications and reopen it before installing or repairing hooks."),cx);
            return;
        }
        let Some(path) = self.native_path(tool, hook) else {
            return;
        };
        let distro = if hook {
            let Some(i) = EXTRA.iter().position(|t| *t == tool) else {
                return;
            };
            self.prefs.appearance.notifications.hook_wsl[i].clone()
        } else {
            self.preferences.native.distro.clone()
        };
        let takeover =
            hook && !remove
                && EXTRA.iter().position(|t| *t == tool).is_some_and(|i| {
                    self.preferences.native.extra_status(i) == HookStatus::Conflict
                });
        let layout = (!hook).then(|| self.current_profile());
        self.preferences.native.busy = true;
        self.preferences.native.review = None;
        cx.notify();
        let request = self.request;
        let section = if hook {
            super::Section::Hooks
        } else {
            super::Section::Statusline
        };
        cx.spawn(async move|this,cx|{
            let review=cx.background_spawn(async move{
                match layout {
                    Some(profile)=>Review::prepare(tool,path,profile,remove,distro),
                    None if takeover=>Review::take_over(tool,path,distro).ok().map(|v|v.1),
                    None=>Review::hook(tool,path,distro,Selection{module,remove}).ok().map(|v|v.1)
                }
            }).await;
            let _=this.update(cx,|ui,cx|{
                ui.preferences.native.busy=false;
                cx.notify();
                if ui.request!=request || ui.confirm.is_some()
                    || ui.page!=crate::workspace::Page::Settings
                    || ui.section!=section {
                    return;
                }
                match review{
                    None=>{
                        let hint=ui.t(
                            "检查失败：核对目录、权限和配置格式。不会覆盖外部或已修改配置。",
                            "Check permissions, path and format. Foreign or modified entries are protected.",
                        );
                        ui.show(hint,cx);
                    }
                    Some(plan) if !ui.ready(&plan)=>{},
                    Some(plan) if plan.action==Action::Same=>ui.show(ui.t("无需更改，当前配置已匹配","No changes required"),cx),
                    Some(plan) if hook=>ui.ask(crate::workspace::Confirm::NativeHooks(Box::new(plan)),cx),
                    Some(plan)=>ui.preferences.native.review=Some(plan)
                }
            });
        }).detach();
    }
    fn ready(&self, r: &Review) -> bool {
        let hook = r.layout.is_none();
        if self.native_path(r.tool, hook).as_ref() != Some(&r.requested) {
            return false;
        }
        if let Some(layout) = &r.layout {
            return self.preferences.native.distro == r.distro
                && serde_json::to_vec(layout).ok()
                    == serde_json::to_vec(&self.current_profile()).ok();
        }
        EXTRA
            .iter()
            .position(|t| *t == r.tool)
            .is_some_and(|i| self.prefs.appearance.notifications.hook_wsl[i] == r.distro)
    }
    pub(crate) fn apply_native_review(&mut self, plan: Review, cx: &mut Context<Self>) {
        if self.preferences.native.busy || !self.provider_writable(cx) || !self.ready(&plan) {
            return;
        }
        let hook = plan.layout.is_none();
        self.preferences.native.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let ok = cx.background_spawn(async move { plan.apply() }).await;
            let _ = this.update(cx, |ui, cx| {
                ui.preferences.native.busy = false;
                if hook {
                    ui.refresh_extra_hooks(cx);
                }
                let message = if ok {
                    ui.t(
                        "已写入并复核，请重新启动对应 CLI",
                        "Verified. Restart the CLI.",
                    )
                } else {
                    ui.t(
                        "配置已变化或写入失败，请检查备份及已写入的设置",
                        "File changed or write failed. Check backups and any changes.",
                    )
                };
                ui.show(message, cx);
            });
        })
        .detach();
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
        let (_, details, label) = plan.description(self);
        col()
            .flex_none()
            .gap(px(8.))
            .p(px(12.))
            .rounded_md()
            .bg(rgb(p.bg))
            .child(text(details, 12., p.sub))
            .child(
                row()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        p.button("native-cancel", self.t("取消", "Cancel"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                ui.preferences.native.review = None;
                                cx.notify();
                            })),
                    )
                    .child(p.button("native-apply", label).on_click(cx.listener(
                        |ui, _, _, cx| {
                            if let Some(plan) = ui.preferences.native.review.take() {
                                ui.apply_native_review(plan, cx);
                            }
                        },
                    ))),
            )
    }
    fn pick_bridge_dir(&mut self, i: usize, cx: &mut Context<Self>) {
        if self.picking || !self.provider_writable(cx) {
            return;
        }
        self.picking = true;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.t("选择 CLI 配置目录", "Select CLI configuration folder")
                    .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                if let Ok(Ok(Some(paths))) = result
                    && let Some(dir) = paths.into_iter().next()
                    && let Some(path) = dir.to_str()
                    && ui.provider_writable(cx)
                {
                    ui.set_extra_hook_path(EXTRA[i], path.to_owned(), cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn get_distros(&mut self, cx: &mut Context<Self>) {
        if self.preferences.native.busy {
            return;
        }
        self.preferences.native.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let names = cx.background_spawn(async { wsl::list() }).await;
            let _ = this.update(cx, |ui, cx| {
                ui.preferences.native.busy = false;
                if names.is_empty() {
                    ui.show(
                        ui.t("未发现可用的 WSL 发行版", "No available WSL distributions"),
                        cx,
                    );
                }
                ui.preferences.native.names = names;
                cx.notify();
            });
        })
        .detach();
    }
    pub(super) fn status_target(&self, p: Theme, cx: &Context<Self>) -> Div {
        let tool = self.current_profile().tool();
        let state = &self.preferences.native;
        let a = &self.prefs.appearance;
        let selected = state.distro.clone();
        let local = self.t("本机", "Local");
        panel(p)
            .child(
                text(self.t("配置环境", "Environment"), 14., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                row()
                    .gap(px(9.))
                    .flex_wrap()
                    .when(!cfg!(windows), |d| d.child(text(local, 13., p.sub)))
                    .when(cfg!(windows), |d| {
                        d.child(
                            p.button("status-local", "")
                                .child(selected.clone().unwrap_or(local.into()))
                                .min_w(px(158.))
                                .child(icon(DOWN, 14., p.sub))
                                .on_click(cx.listener(|ui, _, _, cx| {
                                    if ui.preferences.native.distro.is_some() {
                                        ui.preferences.native.distro = None;
                                        ui.preferences.native.review = None;
                                        cx.notify();
                                    } else {
                                        ui.get_distros(cx);
                                    }
                                })),
                        )
                        .child(
                            p.button("status-wsl", self.t("选择 WSL 发行版", "Choose WSL distro"))
                                .bg(rgb(p.active))
                                .on_click(cx.listener(|ui, _, _, cx| ui.get_distros(cx))),
                        )
                    })
                    .child(row().flex_1())
                    .child(
                        p.button(
                            "status-preview-install",
                            if state.busy {
                                self.t("检查中…", "Checking…")
                            } else {
                                self.t("检查并应用", "Review & apply")
                            },
                        )
                        .on_click(cx.listener(move |ui, _, _, cx| {
                            ui.preview_native(tool, None, false, false, cx)
                        })),
                    )
                    .child(
                        p.button("status-remove", self.t("移除托管配置", "Remove managed"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.preview_native(tool, None, false, true, cx)
                            })),
                    ),
            )
            .when(!state.names.is_empty(), |e| {
                e.child(
                    row().gap(px(6.)).flex_wrap().children(
                        std::iter::once(local.to_owned())
                            .chain(state.names.clone())
                            .enumerate()
                            .map(|(i, name)| {
                                p.button(("status-distro", i), "")
                                    .child(name.clone())
                                    .on_click(cx.listener(move |ui, _, _, cx| {
                                        ui.preferences.native.distro =
                                            (i != 0).then(|| name.clone());
                                        ui.preferences.native.names.clear();
                                        ui.preferences.native.review = None;
                                        cx.notify();
                                    }))
                            }),
                    ),
                )
            })
            .child(text(
                self.native_path(tool, false)
                    .unwrap_or_default()
                    .display()
                    .to_string(),
                12.,
                p.muted,
            ))
            .when(selected.is_some(), |e| {
                e.child(text(
                    self.t(
                        "仅对所选发行版应用；需 Python 3、WSL 互操作和已存在的配置目录。",
                        "Requires Python 3, WSL interop and an existing configuration folder.",
                    ),
                    12.,
                    p.muted,
                ))
            })
            .child(self.review_row(tool, p, cx))
            .child(
                row()
                    .gap(px(6.))
                    .flex_wrap()
                    .child(text(self.t("配置方案", "Profiles"), 13., p.sub))
                    .children(
                        a.layouts
                            .iter()
                            .enumerate()
                            .filter(|(_, v)| v.tool() == tool)
                            .enumerate()
                            .map(|(num, (i, _))| {
                                row()
                                    .child(
                                        p.button(("status-load", i), self.t("方案", "Profile"))
                                            .child((num + 1).to_string())
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                if !ui.provider_writable(cx) {
                                                    return;
                                                }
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
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        p.icon_button(("status-delete", i), CROSS)
                                            .tooltip(p.tip(self.t("删除方案", "Delete profile")))
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                if ui.provider_writable(cx) {
                                                    ui.prefs.appearance.layouts.remove(i);
                                                    ui.save();
                                                    cx.notify();
                                                }
                                            })),
                                    )
                            }),
                    )
                    .child(
                        p.button("status-save", self.t("＋ 保存方案", "+ Save profile"))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if !ui.provider_writable(cx) {
                                    return;
                                }
                                if ui.prefs.appearance.layouts.len() >= 24 {
                                    ui.show(ui.t("最多保存 24 个方案", "Up to 24 profiles"), cx);
                                    return;
                                }
                                let profile = ui.current_profile();
                                ui.prefs.appearance.layouts.push(profile);
                                ui.save();
                                cx.notify();
                            })),
                    ),
            )
    }
}

impl Review {
    pub(crate) fn removing(&self) -> bool {
        self.action == Action::Remove
    }

    pub(crate) fn description(&self, ui: &Workspace) -> (&'static str, String, &'static str) {
        let (title, label) = if self.removing() {
            (
                ui.t("移除托管配置？", "Remove managed configuration?"),
                ui.t("确认移除", "Remove"),
            )
        } else if self.takeover.is_some() {
            (
                ui.t("修复 Hook 配置冲突？", "Repair the hook conflict?"),
                ui.t("修复", "Repair"),
            )
        } else if self.renamed {
            (
                ui.t(
                    "将旧版 Hook 迁至当前 CLI-Manager？",
                    "Migrate old hooks to this CLI-Manager?",
                ),
                ui.t("修复", "Repair"),
            )
        } else {
            (
                ui.t("安装或补全配置？", "Install or repair configuration?"),
                ui.t("确认更新", "Update"),
            )
        };
        let location = self.distro.as_deref().unwrap_or(ui.t("本机", "Local"));
        let mut details = format!("{} · {location}", self.tool.label());
        if let Some(m) = self.module {
            details.push_str(" · ");
            details.push_str(ui.extra_module_name(m));
        }
        details.push_str(&format!("\n{}\n", self.path.display()));
        if let Some(others) = &self.takeover {
            details.push_str(if self.duplicate {
                ui.t(
                    "两个版本各注册了一份。将停用此文件中的重复注册，保留当前程序的注册。\n",
                    "Both editions are registered. The duplicate in this file will be disabled.\n",
                )
            } else {
                ui.t(
                    "已注册的回调将改由当前程序接收，其它应用的 Hook 保持不变。\n",
                    "Registered callbacks will be sent to this program. Other hooks are kept.\n",
                )
            });
            if !others.is_empty() {
                details.push_str(ui.t(
                    "以下程序将不再收到此 CLI 的状态：\n",
                    "These programs will stop receiving status from this CLI:\n",
                ));
                for other in others {
                    details.push_str(&format!("{other}\n"));
                }
            }
        } else if self.renamed {
            details.push_str(if self.action == Action::Remove {
                ui.t(
                    "移除所选事件，包括已识别的旧版注册。\n",
                    "Remove selected events, including verified legacy registrations.\n",
                )
            } else if self.tool == Tool::Pi {
                ui.t(
                    "Pi 扩展中的所有事件将一同改用当前程序。\n",
                    "All Pi extension events will use the current executable.\n",
                )
            } else {
                ui.t(
                    "将选中的旧版回调迁至当前程序。\n",
                    "Migrate selected legacy callbacks to this executable.\n",
                )
            });
        }
        if self.tool == Tool::Grok && self.action != Action::Remove {
            details.push_str(ui.t("同时在 config.toml 关闭 Claude 和 Cursor 兼容 Hook。卸载保留隔离设置。\n","Also disables Claude and Cursor compatibility hooks in config.toml. Removal keeps isolation.\n"));
        }
        details.push_str(ui.t("原文件将在同目录备份，可能包含敏感数据。不会自动授信。请核对程序路径：","Backups beside the file may contain sensitive data. No automatic trust. Verify the program path:"));
        details.push_str(&format!(
            "\n{}",
            std::env::current_exe().unwrap_or_default().display()
        ));
        (title, details, label)
    }
}
