//! Local CLI configuration is separate from the transient launch overrides.
mod cards;
mod config;
mod registration;
mod status_target;
pub(crate) mod wsl;
use super::{
    Appearance, controls,
    statusline::{CODEX_FIELDS, ClaudeStatus, agy},
};
use crate::find::Line;
use crate::settings::{HookModule, HookStatus};
use crate::subagents::bridge::diagnostic;
use crate::{model::Tool, style::*, workspace::Workspace};
use config::Action;
pub(crate) use config::Review;
use gpui::{
    ClipboardItem, Div, FontWeight, Keystroke, MouseButton, PathPromptOptions, prelude::*, px, rgb,
    rgba,
};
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
    fn counts(&self) -> (usize, usize) {
        match self {
            Self::Claude(v) => v.counts(),
            Self::Agy(v) => v.counts(),
            Self::Codex(v) => (1, v.iter().filter(|(_, on)| *on).count()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ProfileEditor {
    New,
    Rename(usize),
}

const MAX_PROFILE_NAME: usize = 32;

fn sanitize_profile_name(raw: &str) -> String {
    raw.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_PROFILE_NAME)
        .collect()
}

fn trim_layout_names(names: &mut Vec<String>) {
    while names.last().is_some_and(|s| s.is_empty()) {
        names.pop();
    }
}

pub(super) fn push_profile(a: &mut Appearance, profile: Profile, raw_name: &str) -> usize {
    let index = a.layouts.len();
    a.layouts.push(profile);
    let name = sanitize_profile_name(raw_name);
    if !name.is_empty() {
        a.layout_names.resize(index, String::new());
        a.layout_names.push(name);
    }
    index
}

pub(super) fn rename_profile(a: &mut Appearance, index: usize, raw_name: &str) {
    if index >= a.layouts.len() {
        return;
    }
    let name = sanitize_profile_name(raw_name);
    if index < a.layout_names.len() {
        a.layout_names[index] = name;
        trim_layout_names(&mut a.layout_names);
    } else if !name.is_empty() {
        a.layout_names.resize(index, String::new());
        a.layout_names.push(name);
    }
}

pub(super) fn remove_profile(a: &mut Appearance, index: usize) -> bool {
    if index >= a.layouts.len() {
        return false;
    }
    a.layouts.remove(index);
    if index < a.layout_names.len() {
        a.layout_names.remove(index);
        trim_layout_names(&mut a.layout_names);
    }
    true
}

#[derive(Default)]
pub(crate) struct Controls {
    distro: Option<String>,
    names: Vec<String>,
    distros_loaded: bool,
    status_distro_menu: bool,
    busy: bool,
    review: Option<Review>,
    state: [Option<Result<config::Overview, HookStatus>>; 5],
    last_callbacks: [Option<diagnostic::Snapshot>; 5],
    paths_open: [bool; 5],
    notes_open: [bool; 5],
    distro_menu: Option<usize>,
    hook_revision: u64,
    active_profile: Option<usize>,
    profile_editor: Option<ProfileEditor>,
    profile_draft: Line,
    confirm_delete_profile: Option<usize>,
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
        self.status_distro_menu = false;
        self.confirm_delete_profile = None;
        self.profile_editor = None;
        self.active_profile = None;
    }
    pub(crate) fn blur(&mut self) {
        self.status_distro_menu = false;
        self.distro_menu = None;
        self.confirm_delete_profile = None;
        self.profile_editor = None;
    }
    pub(super) fn editing_profile(&self) -> bool {
        self.profile_editor.is_some()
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
                    .join("antigravity-cli")
                    .join("settings.json"),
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
        self.load_distros(true, cx);
    }
    fn load_distros(&mut self, notify_empty: bool, cx: &mut Context<Self>) {
        if self.preferences.native.busy {
            return;
        }
        self.preferences.native.busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let names = cx.background_spawn(async { wsl::list() }).await;
            let _ = this.update(cx, |ui, cx| {
                ui.preferences.native.busy = false;
                ui.preferences.native.distros_loaded = true;
                if notify_empty && names.is_empty() {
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
