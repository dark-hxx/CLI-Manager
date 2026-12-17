//! Local CLI configuration is separate from the transient launch overrides.
mod config;
mod wsl;
use super::{
    Appearance,
    statusline::{CODEX_FIELDS, ClaudeStatus, agy},
};
use crate::{model::Tool, style::*, workspace::Workspace};
use config::{Action, Review};
use gpui::{Div, FontWeight, PathPromptOptions, prelude::*, px, rgb};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub(crate) const EXTRA: [Tool; 4] = [Tool::Kimi, Tool::Pi, Tool::Grok, Tool::Agy];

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
    state: [Option<Action>; 4],
    hook_revision: u64,
}
impl Controls {
    pub(crate) fn hook_installed(&self, index: usize) -> Option<bool> {
        self.state[index].map(|action| action == Action::Remove)
    }
    pub(super) fn clear_review(&mut self) {
        self.review = None;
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
            let base = self.prefs.appearance.bridge_dirs[i].clone().or_else(|| {
                if let Some(var) = match tool {
                    Tool::Pi => Some("PI_CODING_AGENT_DIR"),
                    Tool::Grok => Some("GROK_HOME"),
                    _ => None,
                } && let Some(path) = std::env::var_os(var)
                {
                    return Some(PathBuf::from(path));
                }
                Some(dirs::home_dir()?.join([".kimi", ".pi/agent", ".grok", ".gemini"][i]))
            })?;
            return Some(base.join(
                [
                    "config.toml",
                    "extensions/fardock.ts",
                    "hooks/fardock.json",
                    "config/hooks.json",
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
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_spawn(async move {
                    std::array::from_fn(|i| {
                        if !inspect_all && !enabled[i] {
                            return None;
                        }
                        Review::prepare(EXTRA[i], paths[i].clone()?, None, false, None)
                            .map(|v| v.action)
                    })
                })
                .await;
            let _ = this.update(cx, |ui, cx| {
                if ui.preferences.native.hook_revision == revision
                    && EXTRA.map(|t| ui.native_path(t, true)) == original
                    && !ui.preferences.native.busy
                {
                    ui.preferences.native.state = state;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn preview_native(&mut self, tool: Tool, hook: bool, remove: bool, cx: &mut Context<Self>) {
        if self.preferences.native.busy || !self.provider_writable(cx) {
            return;
        }
        let Some(path) = self.native_path(tool, hook) else {
            return;
        };
        let distro = if hook {
            None
        } else {
            self.preferences.native.distro.clone()
        };
        let layout = (!hook).then(|| self.current_profile());
        self.preferences.native.busy = true;
        self.preferences.native.review = None;
        cx.notify();
        cx.spawn(async move|this,cx|{
            let review=cx.background_spawn(async move{Review::prepare(tool,path,layout,remove,distro)}).await;
            let _=this.update(cx,|ui,cx|{
                ui.preferences.native.busy=false;
                match review{
                    None=>ui.show(ui.t("检查失败：请核对目录、权限和配置格式。不会覆盖外部或已修改配置。","Check directory, permissions and format. Foreign or modified settings are protected."),cx),
                    Some(plan) if plan.action==Action::Same=>ui.show(ui.t("无需更改，当前配置已匹配","No changes required"),cx),
                    Some(plan)=>ui.preferences.native.review=Some(plan)
                }
                cx.notify();
            });
        }).detach();
    }
    fn ready(&self, r: &Review) -> bool {
        let hook = r.layout.is_none();
        if self.native_path(r.tool, hook).as_ref() != Some(&r.path) {
            return false;
        }
        if let Some(layout) = &r.layout {
            return self.preferences.native.distro == r.distro
                && serde_json::to_vec(layout).ok()
                    == serde_json::to_vec(&self.current_profile()).ok();
        }
        true
    }
    fn review_row(&self, tool: Tool, hook: bool, p: Theme, cx: &Context<Self>) -> Div {
        let Some(plan) = self
            .preferences
            .native
            .review
            .as_ref()
            .filter(|r| r.tool == tool && hook == r.layout.is_none() && self.ready(r))
        else {
            return col();
        };
        let label = match plan.action {
            Action::Install => self.t("确认安装", "Install"),
            Action::Remove => self.t("确认移除", "Remove"),
            _ => self.t("确认更新", "Update"),
        };
        let warning=self.t(
            "将修改上述 CLI 配置，已有文件会在原目录备份，备份可能包含敏感数据。只在信任当前 CLI-Manager 路径时确认；不会自动授信。",
            "Modifies this CLI file. Backups beside it may contain sensitive data. Only proceed if you trust this executable. No automatic trust.",
        );
        col().flex_none().gap(px(8.)).p(px(12.)).rounded_md().bg(rgb(p.bg))
            .child(text(format!("{} · {} · {}",tool.label(),plan.distro.as_deref().unwrap_or(self.t("本机","Local")),plan.path.display()),13.,p.text))
            .child(text(warning,12.,p.sub))
            .child(text(std::env::current_exe().unwrap_or_default().display().to_string(),12.,p.muted))
            .child(row().justify_end().gap(px(8.))
                .child(p.button("native-cancel",self.t("取消","Cancel")).on_click(cx.listener(|ui,_,_,cx|{ui.preferences.native.review=None;cx.notify();})))
                .child(p.button("native-apply",label).on_click(cx.listener(|ui,_,_,cx|{
                    if !ui.provider_writable(cx){return;}
                    let Some(plan)=ui.preferences.native.review.take().filter(|r|ui.ready(r)) else{return;};
                    let hook=plan.layout.is_none();
                    ui.preferences.native.busy=true;
                    cx.notify();
                    cx.spawn(async move|this,cx|{
                        let ok=cx.background_spawn(async move{plan.apply()}).await;
                        let _=this.update(cx,|ui,cx|{
                            ui.preferences.native.busy=false;
                            if hook{ui.refresh_extra_hooks(cx);}
                            ui.show(if ok{ui.t("已写入并复核，请重新启动对应 CLI","Verified. Restart the CLI.")}else{ui.t("配置已变化或写入失败，请重新检查并核对备份","File changed or write failed. Check the file and backup.")},cx);
                        });
                    }).detach();
                }))))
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
                    && ui.provider_writable(cx)
                {
                    if !crate::extensions::local_path(&dir) {
                        ui.show(ui.t("请选择本机目录", "Choose a local directory"), cx);
                        return;
                    }
                    ui.prefs.appearance.bridge_dirs[i] = Some(dir);
                    ui.preferences.native.review = None;
                    ui.refresh_extra_hooks(cx);
                    ui.save();
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(crate) fn extra_hook_card(
        &self,
        i: usize,
        tool: Tool,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let n = self.prefs.appearance.notifications;
        let open = n.extra_open[i];
        let on = n.extra[i];
        let state = self.preferences.native.state[i];
        let (label, action) = match state {
            Some(Action::Remove) => (
                self.t("已配置", "Configured"),
                self.t("移除 Hook", "Remove hook"),
            ),
            Some(_) => (
                self.t("未安装", "Not installed"),
                self.t("安装 Hook", "Install hook"),
            ),
            None => (
                self.t("需检查目录或冲突", "Check path or conflict"),
                self.t("检查配置", "Inspect"),
            ),
        };
        let hint = [
            self.t(
                "任务开始、审批、恢复、完成与中断。",
                "Turn start, approval, resume, completion and interruption.",
            ),
            self.t(
                "通过本机扩展接收 Pi 会话与 Agent 生命周期。",
                "Receive Pi sessions and agent lifecycle via an extension.",
            ),
            self.t(
                "接收本机任务事件，不修改跨工具兼容开关。",
                "Observe tasks without changing cross-tool compatibility.",
            ),
            self.t(
                "被动接收会话、调用与停止，不接管工具审批。",
                "Observe sessions, invocations and stops without granting permissions.",
            ),
        ][i];
        let note=self.t(
            "开关仅控制新建本机终端。选择已有配置根目录，确保目标父目录存在。请核对 CLI 使用的目录。",
            "Switches affect new local sessions. Check the existing configuration root and parent folder.",
        );
        panel(p)
            .child(
                row()
                    .gap(px(10.))
                    .child(
                        row()
                            .id(("bridge-toggle-extra", i))
                            .cursor_pointer()
                            .flex_1()
                            .min_w_0()
                            .gap(px(10.))
                            .child(crate::editor::tool_icon(tool, p))
                            .child(
                                col()
                                    .gap(px(4.))
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        text(
                                            format!(
                                                "{} {}",
                                                tool.label(),
                                                self.t("Hook 桥接", "Hook bridge")
                                            ),
                                            13.,
                                            p.text,
                                        )
                                        .font_weight(FontWeight::SEMIBOLD),
                                    )
                                    .child(text(hint, 12., p.muted)),
                            )
                            .child(p.badge(label))
                            .child(icon(if open { "ChevronUp" } else { DOWN }, 14., p.sub))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                if ui.provider_writable(cx) {
                                    ui.prefs.appearance.notifications.extra_open[i] ^= true;
                                    ui.save();
                                    cx.notify();
                                }
                            })),
                    )
                    .child(self.preference_switch(
                        ("bridge-enabled-extra", i),
                        on,
                        p,
                        move |ui, _| ui.prefs.appearance.notifications.extra[i] ^= true,
                        cx,
                    )),
            )
            .when(open, |e| {
                e.child(text(
                    self.native_path(tool, true)
                        .unwrap_or_default()
                        .display()
                        .to_string(),
                    12.,
                    p.sub,
                ))
                .child(text(note, 12., p.muted))
                .child(
                    row()
                        .gap(px(8.))
                        .flex_wrap()
                        .child(
                            p.button(("extra-dir", i), self.t("选择目录", "Directory"))
                                .on_click(
                                    cx.listener(move |ui, _, _, cx| ui.pick_bridge_dir(i, cx)),
                                ),
                        )
                        .child(
                            p.button(("extra-auto", i), self.t("恢复默认", "Default"))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if ui.provider_writable(cx) {
                                        ui.prefs.appearance.bridge_dirs[i] = None;
                                        ui.preferences.native.review = None;
                                        ui.refresh_extra_hooks(cx);
                                        ui.save();
                                        cx.notify();
                                    }
                                })),
                        )
                        .child(p.button(("extra-install", i), action).on_click(cx.listener(
                            move |ui, _, _, cx| ui.preview_native(tool, true, false, cx),
                        ))),
                )
                .child(self.review_row(tool, true, p, cx))
            })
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
                    .child(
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
                            ui.preview_native(tool, false, false, cx)
                        })),
                    )
                    .child(
                        p.button("status-remove", self.t("移除托管配置", "Remove managed"))
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.preview_native(tool, false, true, cx)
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
            .child(self.review_row(tool, false, p, cx))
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
                        p.button("status-save", "")
                            .child(p.home(ADD, 14., p.sub))
                            .child(self.t("保存方案", "Save profile"))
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
