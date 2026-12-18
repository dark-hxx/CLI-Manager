//! Local intent and native disk state are deliberately separate. Only a reviewed, single
//! CLI target is written; changing Home must never retarget an earlier selection.
use super::{
    ConfigIssue, Library, Preview, Workspace,
    local::{self, Server},
    mcp_json, native,
};
use crate::{
    model::{Tool, cli_home},
    style::*,
};
use gpui::{Div, FontWeight, prelude::*, px, rgb, rgba};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub(super) const CLIS: [Tool; 2] = [Tool::Claude, Tool::Codex];

pub(super) fn cli_icon(id: String, tool: Tool, enabled: bool, p: Theme) -> gpui::Stateful<Div> {
    let color = if !enabled {
        p.muted
    } else if tool == Tool::Claude {
        0xd87b55
    } else {
        p.green
    };
    let symbol = if tool == Tool::Claude {
        icon("brand/Claude/Color", 19., color)
    } else {
        icon("brand/OpenAI/Mono", 19., color)
    };
    row()
        .id(id)
        .size(px(34.))
        .justify_center()
        .rounded_full()
        .child(symbol)
        .when(enabled, |el| el.bg(rgba(color << 8 | 0x24)))
        .when(!enabled, |el| el.opacity(0.55))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    tool: Tool,
    path: PathBuf,
    names: BTreeSet<String>,
}

impl Selection {
    fn matches(&self, tool: Tool, path: &Path) -> bool {
        self.tool == tool && local::same_path(&self.path, path)
    }
}

impl Library {
    pub(super) fn valid_selections(&self) -> bool {
        self.selections.len() <= 32
            && self.selections.iter().enumerate().all(|(i, s)| {
                CLIS.contains(&s.tool)
                    && local::local_path(&s.path)
                    && !s.names.is_empty()
                    && s.names.iter().all(|k| self.mcp.servers.contains_key(k))
                    && !self.selections[..i]
                        .iter()
                        .any(|p| p.matches(s.tool, &s.path))
            })
    }

    pub(super) fn change_key(&mut self, old: &str, new: Option<&str>) {
        if let Some(i) = self.order.iter().position(|name| name == old) {
            if let Some(name) = new {
                self.order[i] = name.to_owned()
            } else {
                self.order.remove(i);
            }
        }
        if self.imported.remove(old)
            && let Some(name) = new
        {
            self.imported.insert(name.to_owned());
        }
        for selection in &mut self.selections {
            if selection.names.remove(old)
                && let Some(name) = new
            {
                selection.names.insert(name.to_owned());
            }
        }
        self.selections.retain(|s| !s.names.is_empty());
        // Keep native bindings under the old key until the user confirms its removal.
    }

    fn selection(&self, tool: Tool, path: &Path) -> Option<&Selection> {
        self.selections.iter().find(|s| s.matches(tool, path))
    }

    fn selected(&self, tool: Tool, path: &Path, name: &str) -> bool {
        self.selection(tool, path)
            .is_some_and(|s| s.names.contains(name))
    }

    fn pending_count(&self, tool: Tool, path: &Path) -> usize {
        let saved = self.native.enabled(tool, path);
        let Some(selection) = self.selection(tool, path) else {
            return saved.len();
        };
        let removed = saved
            .keys()
            .filter(|name| !selection.names.contains(*name))
            .count();
        let modified = selection
            .names
            .iter()
            .filter(|name| saved.get(*name) != self.mcp.servers.get(*name))
            .count();
        removed + modified
    }

    fn select(&mut self, tool: Tool, path: &Path, name: &str) -> bool {
        if !self.mcp.servers.contains_key(name) || !CLIS.contains(&tool) || !local::local_path(path)
        {
            return false;
        }
        if let Some(s) = self.selections.iter_mut().find(|s| s.matches(tool, path)) {
            if !s.names.remove(name) {
                s.names.insert(name.to_owned());
            }
            self.selections.retain(|s| !s.names.is_empty());
        } else {
            if self.selections.len() >= 32 {
                return false;
            }
            self.selections.push(Selection {
                tool,
                path: path.to_owned(),
                names: BTreeSet::from([name.to_owned()]),
            });
        }
        true
    }

    fn desired(&self, tool: Tool, path: &Path) -> BTreeMap<String, Server> {
        let mut desired = BTreeMap::new();
        if let Some(selection) = self.selection(tool, path) {
            for name in &selection.names {
                if let Some(server) = self.mcp.servers.get(name) {
                    desired.insert(name.clone(), server.clone());
                }
            }
        }
        desired
    }

    fn change(&self, tool: Tool, path: &Path) -> Change {
        Change {
            tool,
            path: path.to_owned(),
            saved: self.native.enabled(tool, path).clone(),
            desired: self.desired(tool, path),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Change {
    tool: Tool,
    path: PathBuf,
    saved: BTreeMap<String, Server>,
    desired: BTreeMap<String, Server>,
}

pub(super) struct Confirmation {
    change: Change,
    review: native::Review,
}

#[derive(Default)]
pub(super) struct Native {
    pub(super) homes: [Option<PathBuf>; 2],
    paths: [Option<PathBuf>; 2],
    checked: [Option<Result<(), ConfigIssue>>; 2],
    pub(super) review: Option<Confirmation>,
    pub(super) writing: bool,
}

impl Workspace {
    pub(crate) fn resolve_extension_homes(&mut self) {
        let homes =
            CLIS.map(|tool| cli_home::config_dir(tool, self.prefs.session_sources.home(tool)));
        let paths = [0, 1].map(|i| self.mcp_path(CLIS[i], homes[i].as_deref()));
        if self.extensions.native.paths != paths || self.extensions.native.homes != homes {
            self.extensions.native = Native {
                paths,
                homes,
                ..Default::default()
            };
        }
    }

    fn extension_home(&self, tool: Tool) -> Option<PathBuf> {
        let dir = cli_home::config_dir(tool, self.prefs.session_sources.home(tool));
        self.mcp_path(tool, dir.as_deref())
    }

    fn mcp_path(&self, tool: Tool, dir: Option<&Path>) -> Option<PathBuf> {
        let path = native::config_path(tool, dir?, self.prefs.session_sources.home(tool).is_some());
        local::local_path(&path).then_some(path)
    }

    fn toggle_mcp(&mut self, i: usize, name: &str, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking || !self.provider_writable(cx) {
            return;
        }
        let Some(path) = self.extensions.native.paths[i].clone() else {
            return;
        };
        let tool = CLIS[i];
        if self.extension_home(tool).as_ref() != Some(&path) {
            self.resolve_extension_homes();
            self.show(
                self.t(
                    "CLI Home 已变化，请重新选择",
                    "CLI Home changed. Select again.",
                ),
                cx,
            );
            return;
        }
        if !self.prefs.extensions.select(tool, &path, name) {
            self.show(
                self.t(
                    "目标无效或超过 32 个 CLI 目标",
                    "Invalid destination or limit of 32 CLI targets reached",
                ),
                cx,
            );
            return;
        }
        self.preedit.clear();
        self.extensions.searching = false;
        self.extensions.selected = None;
        self.save_provider_change(
            self.t(
                "已记录选择，尚未更改 CLI 配置",
                "Selection saved locally. CLI configuration unchanged.",
            )
            .into(),
            cx,
        );
    }

    pub(super) fn cli_toggles(&self, name: &str, p: Theme, cx: &Context<Self>) -> Div {
        let mut toggles = row().flex_none().gap(px(4.));
        for (i, tool) in CLIS.into_iter().enumerate() {
            let path = self.extensions.native.paths[i].as_deref();
            let enabled = path.is_some_and(|path| self.prefs.extensions.selected(tool, path, name));
            let label = match (path, enabled) {
                (None, _) => self.t("请先选择可用的 CLI Home", "Choose a CLI Home first"),
                (_, true) => self.t(
                    "已选择 · 点击停用，保存后写入",
                    "Selected · Click to turn off, then save",
                ),
                _ => self.t("点击启用，保存后写入", "Click to enable, then save"),
            };
            let key = name.to_owned();
            toggles = toggles.child(
                cli_icon(format!("cli-{i}-{name}"), tool, enabled, p)
                    .tooltip(p.tip(format!("{} · {label}", tool.label())))
                    .when(path.is_some(), |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)).opacity(1.))
                            .on_click(cx.listener(move |ui, _, _, cx| ui.toggle_mcp(i, &key, cx)))
                    }),
            );
        }
        toggles
    }

    fn issue_label(&self, issue: ConfigIssue) -> &'static str {
        match issue {
            ConfigIssue::Unsafe => self.t(
                "路径不安全或 CLI Home 不可用，请先检查供应商设置。",
                "Unsafe path or unavailable CLI Home. Check Providers.",
            ),
            ConfigIssue::Format => self.t(
                "配置格式不受支持或含重复键，未覆盖。",
                "Unsupported configuration or duplicate keys. Not overwritten.",
            ),
            ConfigIssue::Limit => self.t(
                "超出限制：配置 256 KiB，每个目标 128 项，最多 32 个目标。",
                "Limits: 256 KiB, 128 entries per target, 32 targets.",
            ),
            ConfigIssue::Changed => self.t(
                "同名外部项、托管项或文件已变化。请检查原生配置，未强制覆盖。",
                "External name conflict or changed configuration. Inspect the native file.",
            ),
            ConfigIssue::Io | ConfigIssue::Busy | ConfigIssue::Permission => self.t(
                "无法访问文件，请检查目录、占用和权限。",
                "Check the directory, file locks and permissions.",
            ),
            ConfigIssue::Incomplete => self.t(
                "写入或复核未完成，请检查原文件及备份。",
                "Write or verification incomplete. Check the original and backup.",
            ),
        }
    }

    fn start_mcp_task(&mut self, cx: &mut Context<Self>) -> u64 {
        self.preedit.clear();
        self.extensions.searching = false;
        self.extensions.busy = true;
        cx.notify();
        self.extensions.epoch
    }

    pub(super) fn check_mcp_targets(&mut self, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking {
            return;
        }
        self.resolve_extension_homes();
        let paths = self.extensions.native.paths.clone();
        let state = self.prefs.extensions.native.clone();
        let epoch = self.start_mcp_task(cx);
        let task = cx.background_spawn(async move {
            [0, 1].map(|i| {
                paths[i]
                    .as_deref()
                    .map(|path| native::check(CLIS[i], path, &state))
            })
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                if ui.extensions.epoch == epoch {
                    ui.extensions.native.checked = results;
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn has_mcp_changes(&self) -> bool {
        self.pending_targets().next().is_some()
    }

    pub(super) fn inspect_target(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking {
            return;
        }
        self.preedit.clear();
        self.extensions.searching = false;
        let Some(index) = index else {
            match self.prefs.extensions.mcp.preview() {
                Ok(text) => self.extensions.preview = Some(Preview::Library(text)),
                Err(issue) => self.extension_error(issue, cx),
            }
            cx.notify();
            return;
        };
        self.resolve_extension_homes();
        let tool = CLIS[index];
        let Some(path) = self.extensions.native.paths[index].clone() else {
            self.extensions.preview = Some(Preview::Native {
                index,
                result: Err(ConfigIssue::Unsafe),
            });
            cx.notify();
            return;
        };
        let desired = self.prefs.extensions.desired(tool, &path);
        let state = self.prefs.extensions.native.clone();
        let epoch = self.start_mcp_task(cx);
        let task = cx.background_spawn(async move { native::inspect(tool, path, state, desired) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                if ui.extensions.epoch == epoch {
                    ui.extensions.preview = Some(Preview::Native { index, result });
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn inspection_view(&self, preview: &Preview, p: Theme, cx: &Context<Self>) -> Div {
        let selected = match preview {
            Preview::Native { index, .. } => Some(*index),
            _ => None,
        };
        let labels = [
            CLIS[0].label(),
            CLIS[1].label(),
            self.t("本地清单", "Local manifest"),
        ];
        let tabs = row()
            .p(px(3.))
            .gap(px(4.))
            .rounded_lg()
            .bg(rgb(p.rail))
            .children(labels.into_iter().enumerate().map(|(i, label)| {
                let target = (i < CLIS.len()).then_some(i);
                let active = target == selected;
                row()
                    .id(("projection", i))
                    .h(px(30.))
                    .flex_1()
                    .justify_center()
                    .rounded_md()
                    .when(active, |el| el.bg(rgb(p.active)))
                    .child(text(label, 13., if active { p.accent } else { p.sub }))
                    .when(!active, |el| {
                        el.cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.hover)))
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.inspect_target(target, cx)),
                            )
                    })
            }));
        let panel = col().gap(px(11.)).child(tabs);
        let (index, result) = match preview {
            Preview::Import { text, .. } => return col().child(mcp_json(text, p)),
            Preview::Library(json) => {
                return panel
                    .child(text(
                        self.t(
                            "CLI-Manager 全部本地定义，不等于 CLI 已选择的服务。",
                            "All local definitions, independent of CLI selection.",
                        ),
                        13.,
                        p.sub,
                    ))
                    .child(mcp_json(json, p));
            }
            Preview::Native { index, result } => (*index, result),
        };
        let panel = panel.when_some(self.extensions.native.paths[index].as_ref(), |el, path| {
            el.child(text(path.display().to_string(), 13., p.text))
        });
        let view = match result {
            Ok(view) => view,
            Err(e) => return panel.child(text(self.issue_label(*e), 13., p.red)),
        };
        let status = if view.changed {
            self.t("待保存", "Pending")
        } else {
            self.t("无需变更", "No changes")
        };
        let fingerprint = view
            .fingerprint
            .as_deref()
            .unwrap_or_else(|| self.t("文件不存在", "No file"));
        let meta = row()
            .flex_wrap()
            .gap(px(8.))
            .child(p.badge(if CLIS[index] == Tool::Claude {
                "JSON"
            } else {
                "TOML"
            }))
            .child(p.badge(format!(
                "{} {}",
                self.t("已选择", "Selected"),
                view.selected
            )))
            .child(
                p.badge(status)
                    .text_color(rgb(if view.changed { p.accent } else { p.green })),
            )
            .child(text(
                format!(
                    "{} · {fingerprint}",
                    self.t("原文件指纹", "Original fingerprint")
                ),
                12.,
                p.sub,
            ));
        let note = self.t(
            "只读预览：仅显示所选服务的目标配置，不展示外部配置。要写入请关闭预览并选择「保存到 CLI」。",
            "Read only. Preview of selected services without external settings. Close and use Save to CLI to apply."
        );
        let panel = panel.child(meta).child(text(note, 13., p.sub));
        if view.selected == 0 {
            panel.child(text(
                self.t(
                    "未选择服务，目标托管列表为空。",
                    "No selected services in the target configuration.",
                ),
                13.,
                p.muted,
            ))
        } else {
            panel.child(mcp_json(&view.content, p))
        }
    }

    fn pending_targets(&self) -> impl Iterator<Item = (usize, &Path, usize)> {
        CLIS.into_iter().enumerate().filter_map(|(i, tool)| {
            let path = self.extensions.native.paths[i].as_deref()?;
            let count = self.prefs.extensions.pending_count(tool, path);
            (count != 0).then_some((i, path, count))
        })
    }

    pub(super) fn preview_target(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking || !self.provider_writable(cx) {
            return;
        }
        let target = self
            .pending_targets()
            .find(|(i, ..)| index.is_none_or(|n| n == *i));
        let Some((i, path, _)) = target else {
            self.show(self.t("当前没有待保存目标", "No pending CLI changes"), cx);
            return;
        };
        let change = self.prefs.extensions.change(CLIS[i], path);
        if self.extension_home(change.tool).as_ref() != Some(&change.path) {
            self.resolve_extension_homes();
            self.show(
                self.t(
                    "CLI Home 已变化，请重新预览",
                    "CLI Home changed. Preview again.",
                ),
                cx,
            );
            return;
        }
        let state = self.prefs.extensions.native.clone();
        let epoch = self.start_mcp_task(cx);
        let task = cx.background_spawn(async move {
            native::preview(
                change.tool,
                change.path.clone(),
                state,
                change.desired.clone(),
            )
            .map(|review| Confirmation { review, change })
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                cx.notify();
                if ui.extensions.epoch != epoch {
                    return;
                }
                match result {
                    Ok(view) => {
                        ui.extensions.native.checked[i] = None;
                        ui.extensions.native.review = Some(view);
                    }
                    Err(e) => ui.extensions.native.checked[i] = Some(Err(e)),
                }
            });
        })
        .detach();
    }

    fn apply_target(&mut self, cx: &mut Context<Self>) {
        if self.extensions.busy || !self.provider_writable(cx) {
            return;
        }
        let Some(Confirmation { review, change }) = self.extensions.native.review.take() else {
            return;
        };
        let tool = change.tool;
        if self.extension_home(tool).as_ref() != Some(&change.path)
            || change != self.prefs.extensions.change(tool, &change.path)
        {
            self.resolve_extension_homes();
            self.show(
                self.t(
                    "目标或选择已变化，请重新预览",
                    "Target or selection changed. Preview again.",
                ),
                cx,
            );
            return;
        }
        let i = usize::from(tool == Tool::Codex);
        self.extensions.native.writing = true;
        self.start_mcp_task(cx);
        let task = cx.background_spawn(async move { review.apply() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                ui.extensions.native.writing = false;
                ui.extensions.native.checked[i] = Some(result.as_ref().map(|_| ()).map_err(|e| *e));
                match result {
                    Ok(state) => {
                        ui.prefs.extensions.native = state;
                        ui.save_provider_change(
                            format!(
                                "{} · {}",
                                tool.label(),
                                ui.t(
                                    "配置已写入并复核，未运行命令",
                                    "Configuration verified. No commands run."
                                )
                            ),
                            cx,
                        );
                        if !ui.has_mcp_changes()
                            && let Some(dest) = ui.extensions.leave.take()
                        {
                            ui.finish_leave(dest, cx);
                        }
                    }
                    Err(e) => ui.show(ui.issue_label(e), cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn save_mcp_button(&self, p: Theme, cx: &Context<Self>) -> gpui::Stateful<Div> {
        let pending = self.has_mcp_changes();
        p.primary("save-mcp-target")
            .h(px(32.))
            .px(px(11.))
            .text_size(px(13.))
            .child(icon(CHECK, 14., p.on_primary))
            .child(self.t("保存到 CLI", "Save to CLI"))
            .when(!pending, |el| el.opacity(0.42).cursor_default())
            .when(pending, |el| {
                el.tooltip(p.tip("Ctrl+S"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.preview_target(None, cx)))
            })
    }

    pub(super) fn mcp_pending(&self, p: Theme, cx: &Context<Self>) -> Div {
        let state = &self.extensions.native;
        let pending = self.pending_targets();
        let mut panel = col().flex_none().gap(px(6.));
        let mut checked = Vec::new();
        for (i, tool) in CLIS.into_iter().enumerate() {
            let label = tool.label();
            match (state.paths[i].as_ref(), state.checked[i]) {
                (None, _) => {
                    panel = panel.child(text(
                        format!("{label} · {}", self.issue_label(ConfigIssue::Unsafe)),
                        12.,
                        p.red,
                    ))
                }
                (_, Some(Err(e))) => {
                    panel = panel.child(text(
                        format!("{label} · {}", self.issue_label(e)),
                        12.,
                        p.red,
                    ))
                }
                (_, Some(Ok(()))) => checked.push(label),
                _ => {}
            }
        }
        if !checked.is_empty() {
            panel = panel.child(text(
                format!(
                    "{} · {}",
                    checked.join(" / "),
                    self.t(
                        "已复核上次写入的托管项，不代表 CLI 已加载。",
                        "Last managed configuration checked, not CLI activation."
                    )
                ),
                12.,
                p.green,
            ));
        }
        for (i, path, count) in pending {
            let message = format!(
                "{}   ·   {} {}   ·   {}",
                CLIS[i].label(),
                self.t("待保存", "Pending"),
                count,
                path.display()
            );
            panel = panel.child(
                row()
                    .p(px(8.))
                    .gap(px(8.))
                    .bg(rgb(p.active))
                    .rounded_md()
                    .child(icon(FILE, 15., p.accent))
                    .child(
                        text(&message, 12., p.text)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .id(("mcp-target", i))
                            .tooltip(p.tip(message)),
                    )
                    .child(
                        p.button(("review", i), "")
                            .h(px(26.))
                            .child(self.t("核对变更", "Review"))
                            .child(icon(CHEVRON, 13., p.sub))
                            .on_click(
                                cx.listener(move |ui, _, _, cx| ui.preview_target(Some(i), cx)),
                            ),
                    ),
            );
        }
        panel
    }

    pub(super) fn mcp_confirmation(
        &self,
        view: &Confirmation,
        p: Theme,
        cx: &Context<Self>,
    ) -> Div {
        let change = &view.change;
        let title = format!(
            "{} · {}",
            change.tool.label(),
            self.t("原生配置变更", "Native changes")
        );
        let header = row()
            .flex_wrap()
            .gap(px(8.))
            .child(text(title, 16., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(gpui::div().flex_1())
            .child(
                p.button("cancel-cli", self.t("取消", "Cancel"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.extensions.native.review = None;
                        cx.notify();
                    })),
            )
            .child(
                p.primary("confirm-cli")
                    .h(px(32.))
                    .text_size(px(13.))
                    .child(self.t("信任并写入", "Trust and write"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.apply_target(cx))),
            );
        let warning = self.t(
            "仅写入此 CLI，其他目标需另行确认。CLI 下次加载配置时可能执行命令，请先核对来源和参数。",
            "Only this CLI will change. It may run these commands when loading its configuration. Verify the arguments and source."
        );
        let mut panel = col()
            .flex_none()
            .gap(px(12.))
            .p(px(16.))
            .rounded_lg()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(header)
            .child(text(change.path.display().to_string(), 13., p.text))
            .child(text(warning, 13., p.accent));
        if let Some(path) = view.review.backup() {
            panel = panel.child(text(
                format!(
                    "{} · {}",
                    self.t(
                        "原文件备份（可能含敏感信息）",
                        "Original backup (may contain secrets)"
                    ),
                    path.display()
                ),
                12.,
                p.sub,
            ));
        }
        for key in change
            .saved
            .keys()
            .filter(|k| !change.desired.contains_key(*k))
        {
            panel = panel.child(text(
                format!(
                    "−  {}   ·   {key}",
                    self.t("移除托管项", "Remove managed entry")
                ),
                13.,
                p.red,
            ));
        }
        for (key, server) in &change.desired {
            let label = match change.saved.get(key) {
                None => self.t("新增", "Add"),
                Some(old) if old != server => self.t("更新", "Update"),
                _ => continue,
            };
            let json = serde_json::to_string(server).unwrap_or_default();
            panel = panel.child(
                col()
                    .gap(px(4.))
                    .child(text(format!("{label}   ·   {key}"), 13., p.green))
                    .child(
                        text(json, 13., p.text)
                            .font_family(crate::platform::CODE_FONT)
                            .bg(rgb(p.rail))
                            .rounded_md()
                            .p(px(8.)),
                    ),
            );
        }
        panel
    }
}

#[test]
#[cfg(any(windows, target_os = "macos"))]
fn renamed_or_removed_items_stay_pending_until_the_next_explicit_save() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let tool = Tool::Codex;
    let path = tmp.path().join("config.toml");
    let mut lib = Library::default();
    lib.mcp.servers.insert(
        "docs".into(),
        Server {
            command: "example".into(),
            args: vec![],
        },
    );
    assert!(lib.select(tool, &path, "docs"));
    let approved = native::preview(
        tool,
        path.clone(),
        lib.native.clone(),
        lib.desired(tool, &path),
    )
    .unwrap();
    lib.native = approved.apply().unwrap();
    let original = std::fs::read(&path)?;
    assert_eq!(lib.pending_count(tool, &path), 0);
    let mut server = lib.mcp.servers.remove("docs").unwrap();
    server.command = "edited".into();
    lib.mcp.servers.insert("docs".into(), server.clone());
    assert_eq!(lib.pending_count(tool, &path), 1);
    lib.mcp.servers.remove("docs");
    lib.mcp.servers.insert("new".into(), server);
    lib.change_key("docs", Some("new"));
    assert_eq!(lib.pending_count(tool, &path), 2);
    lib.mcp.servers.remove("new");
    lib.change_key("new", None);
    let lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert!(lib.valid());
    assert_eq!(lib.pending_count(tool, &path), 1);
    let change = lib.change(tool, &path);
    assert!(change.desired.is_empty() && change.saved.contains_key("docs"));
    assert_eq!(std::fs::read(path)?, original);
    Ok(())
}

#[test]
fn toggles_are_home_scoped_and_never_write_without_native_review() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("config.toml");
    let other = tmp.path().join("other/config.toml");
    let mut lib = Library::default();
    let tool = Tool::Codex;
    lib.mcp.servers.insert(
        "local".into(),
        Server {
            command: "echo".into(),
            args: vec!["a".into()],
        },
    );
    lib.imported.insert("local".into());
    assert!(lib.select(tool, &path, "local"));
    assert_eq!(lib.pending_count(tool, &path), 1);
    assert_eq!(lib.pending_count(tool, &other), 0);
    let mut lib: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert!(lib.valid() && !path.exists());
    let server = lib.mcp.servers.remove("local").unwrap();
    lib.mcp.servers.insert("new".into(), server);
    lib.change_key("local", Some("new"));
    assert!(lib.selected(tool, &path, "new") && lib.imported.contains("new"));
    assert!(lib.select(tool, &path, "new"));
    assert_eq!(lib.pending_count(tool, &path), 0);
    assert!(lib.valid() && !path.exists());
    Ok(())
}
