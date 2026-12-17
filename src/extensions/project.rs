use super::{
    deploy::{Agent, Issue, Request, Review, Source, Status},
    mcp_json,
};
use crate::{
    model::Project,
    settings::Section,
    style::{CHECK, DOWN, Theme, col, dot, icon, row, text},
    workspace::{Page, Workspace},
};
use gpui::{
    Div, FontWeight, ScrollStrategy, UniformListScrollHandle, prelude::*, px, rgb, uniform_list,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Default)]
pub(super) struct Delivery {
    project: Option<u64>,
    picking: Option<u64>,
    scroll: UniformListScrollHandle,
    pub open: bool,
    pub review: Option<Review>,
    selected: BTreeSet<String>,
    pub(super) mcp_checks: BTreeMap<String, Status>,
    pub(super) skill_checks: BTreeMap<(PathBuf, Agent), Status>,
    error: Option<Issue>,
}

impl Delivery {
    pub fn close(&mut self) {
        self.open = false;
        self.picking = None;
        self.review = None;
        self.selected.clear();
        self.error = None;
    }

    pub fn back(&mut self) {
        if self.picking.take().is_some() {
            return;
        }
        self.error = None;
        if self.review.take().is_none() {
            self.close();
        }
    }
}

impl Workspace {
    pub(crate) fn open_project_extensions(&mut self, project: u64, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking {
            self.show(
                self.t("请等待当前操作完成", "Wait for the current operation"),
                cx,
            );
            return;
        }
        if self.prefs.project(project).is_none_or(|p| p.ssh.is_some()) {
            self.show(self.t("请选择本地项目", "Select a local project"), cx);
            return;
        }
        self.navigate(Page::Settings, cx);
        self.section = Section::Extensions;
        self.resolve_extension_homes();
        self.extensions.delivery.project = Some(project);
        self.extensions.delivery.open = true;
        cx.notify();
    }

    pub(super) fn show_deployment(&mut self, cx: &mut Context<Self>) {
        let target = self.extension_target().map(|p| p.id);
        self.extensions.delivery.open = true;
        self.extensions.delivery.project = target;
        if target.is_none() {
            self.toggle_deployment_picker(cx);
        }
    }

    fn toggle_deployment_picker(&mut self, cx: &mut Context<Self>) {
        if self.extensions.delivery.picking.take().is_none() {
            let active = self.extension_target().map(|p| p.id);
            let mut local = self.prefs.projects.iter().filter(|p| p.ssh.is_none());
            let entry = active.or_else(|| local.next().map(|p| p.id));
            let menu = &mut self.extensions.delivery;
            menu.review = None;
            menu.error = None;
            menu.picking = entry;
            if let Some(index) = active.and_then(|id| local.position(|p| p.id == id)) {
                menu.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            }
        }
        cx.notify();
    }

    pub(super) fn deployment_picker_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(selected) = self.extensions.delivery.picking else {
            return false;
        };
        match key {
            "escape" => self.extensions.delivery.picking = None,
            "enter" => self.open_project_extensions(selected, cx),
            "up" | "down" => {
                let ids: Vec<_> = self
                    .prefs
                    .projects
                    .iter()
                    .filter(|p| p.ssh.is_none())
                    .map(|p| p.id)
                    .collect();
                let Some(at) = ids.iter().position(|&id| id == selected) else {
                    return true;
                };
                let next = if key == "up" {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(ids.len() - 1)
                };
                let menu = &mut self.extensions.delivery;
                menu.picking = Some(ids[next]);
                menu.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            }
            _ => return true,
        }
        cx.notify();
        true
    }

    fn deployment_picker(&self, selected: u64, p: Theme, cx: &Context<Self>) -> Div {
        let indices: Vec<_> = self
            .prefs
            .projects
            .iter()
            .enumerate()
            .filter_map(|(i, item)| item.ssh.is_none().then_some(i))
            .collect();
        let count = indices.len();
        col()
            .h(px(4. + count.min(6) as f32 * 46.))
            .flex_none()
            .bg(rgb(p.panel))
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.line))
            .overflow_hidden()
            .child(
                uniform_list(
                    "deployment-options",
                    count,
                    cx.processor(move |ui, range: std::ops::Range<usize>, _, cx| {
                        range
                            .filter_map(|i| {
                                let entry = ui.prefs.projects.get(indices[i])?;
                                let id = entry.id;
                                Some(
                                    row().w_full().h(px(46.)).child(
                                        row()
                                            .id(("project-choice", id))
                                            .w_full()
                                            .h_full()
                                            .px(px(12.))
                                            .gap(px(8.))
                                            .when(id == selected, |el| el.bg(rgb(p.active)))
                                            .hover(move |s| s.bg(rgb(p.hover)))
                                            .cursor_pointer()
                                            .child(
                                                col()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        text(
                                                            format!("{}  #{}", entry.name, id),
                                                            13.,
                                                            p.text,
                                                        )
                                                        .truncate(),
                                                    )
                                                    .child(
                                                        text(
                                                            entry.path.display().to_string(),
                                                            12.,
                                                            p.muted,
                                                        )
                                                        .truncate(),
                                                    ),
                                            )
                                            .when(
                                                ui.extensions.delivery.project == Some(id),
                                                |el| el.child(icon(CHECK, 15., p.accent)),
                                            )
                                            .on_click(cx.listener(move |ui, _, _, cx| {
                                                ui.open_project_extensions(id, cx)
                                            })),
                                    ),
                                )
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.extensions.delivery.scroll)
                .size_full(),
            )
    }

    pub(super) fn extension_target(&self) -> Option<&Project> {
        let id = self.extensions.delivery.project.or(self.prefs.last)?;
        self.prefs.project(id).filter(|p| p.ssh.is_none())
    }

    fn still_current(&self, request: &Request) -> bool {
        if !self.extensions.delivery.open
            || self.page != Page::Settings
            || self.section != Section::Extensions
            || self.extensions.delivery.project != Some(request.project)
            || self
                .extension_target()
                .is_none_or(|p| p.path != request.root)
        {
            return false;
        }
        match &request.source {
            Source::Mcp(_) => {
                Source::selected(
                    &self.prefs.extensions.mcp,
                    &self.extensions.delivery.selected,
                )
                .as_ref()
                    == Ok(&request.source)
            }
            Source::Skill(dir, _) => self.prefs.extensions.skills.contains(dir),
        }
    }

    fn inspect_deployment(&mut self, source: Source, cx: &mut Context<Self>) {
        let Some(project) = self.extension_target() else {
            return;
        };
        let request = Request {
            project: project.id,
            root: project.path.clone(),
            source,
        };
        self.deploy_io(request, None, cx);
    }

    pub(super) fn inspect_local_mcp(&mut self, name: Option<&str>, cx: &mut Context<Self>) {
        if self.extension_target().is_none() || self.extensions.busy || self.picking {
            return;
        }
        self.preedit.clear();
        self.extensions.searching = false;
        self.show_deployment(cx);
        self.extensions.delivery.selected = match name {
            Some(name) => BTreeSet::from([name.to_owned()]),
            None => self.prefs.extensions.mcp.servers.keys().cloned().collect(),
        };
        self.preview_selected_mcp(cx);
    }

    pub(super) fn inspect_local_skill(
        &mut self,
        path: PathBuf,
        agent: Agent,
        cx: &mut Context<Self>,
    ) {
        if self.extension_target().is_none() || self.extensions.busy || self.picking {
            return;
        }
        self.preedit.clear();
        self.extensions.searching = false;
        self.show_deployment(cx);
        self.inspect_deployment(Source::Skill(path, agent), cx);
    }

    fn deploy_io(&mut self, request: Request, approved: Option<Review>, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking {
            return;
        }
        if !self.still_current(&request) {
            self.extensions.delivery.review = None;
            self.extensions.delivery.error = Some(Issue::Changed);
            cx.notify();
            return;
        }
        self.extensions.busy = true;
        if matches!(request.source, Source::Mcp(_)) {
            self.extensions.delivery.mcp_checks.clear();
        }
        if let Source::Skill(dir, agent) = &request.source {
            self.extensions
                .delivery
                .skill_checks
                .remove(&(dir.clone(), *agent));
        }
        self.extensions.delivery.review = None;
        self.extensions.delivery.error = None;
        let epoch = self.extensions.epoch;
        let write = approved.is_some();
        let job = request.clone();
        let work = cx.background_spawn(async move {
            match approved {
                Some(review) => review.install(),
                None => job.inspect(),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                cx.notify();
                if ui.extensions.epoch != epoch || !ui.still_current(&request) {
                    return;
                }
                match result {
                    Ok(review) => {
                        if let Some(plan) = &review.mcp {
                            ui.extensions.delivery.mcp_checks.clone_from(&plan.rows);
                        }
                        if let Source::Skill(dir, agent) = &request.source {
                            ui.extensions
                                .delivery
                                .skill_checks
                                .insert((dir.clone(), *agent), review.status);
                        }
                        ui.extensions.delivery.review = Some(review);
                        if write {
                            ui.show(
                                ui.t(
                                    "已写入并核对项目文件，未执行命令。",
                                    "Project files saved and verified. Nothing was run.",
                                ),
                                cx,
                            );
                        }
                    }
                    Err(issue) => ui.extensions.delivery.error = Some(issue),
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn extension_target_card(&self, p: Theme, cx: &Context<Self>) -> Div {
        let Some(target) = self.extension_target() else {
            return if self.prefs.projects.iter().any(|p| p.ssh.is_none()) {
                row().child(
                    p.button(
                        "choose-extension-project",
                        self.t("选择本地项目", "Select a local project"),
                    )
                    .child(icon(DOWN, 14., p.sub))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        if ui.extensions.delivery.open {
                            ui.toggle_deployment_picker(cx);
                        } else {
                            ui.show_deployment(cx);
                        }
                    })),
                )
            } else {
                text(
                    self.t(
                        "尚无可用的本地项目，请先添加本地终端。",
                        "Add a local project first.",
                    ),
                    13.,
                    p.sub,
                )
            };
        };
        let id = target.id;
        let title = format!(
            "{} · {}  #{}",
            self.t("目标项目", "Target project"),
            target.name,
            id
        );
        let path = target.path.display().to_string();
        let open = self.extensions.delivery.open;
        row()
            .flex_none()
            .gap(px(12.))
            .bg(rgb(p.rail))
            .border_1()
            .border_color(rgb(p.line))
            .rounded_lg()
            .p(px(12.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(
                        text(title, 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate(),
                    )
                    .child(
                        text(&path, 12., p.sub)
                            .truncate()
                            .id("deployment-root")
                            .tooltip(p.tip(path)),
                    ),
            )
            .when(
                open && self
                    .prefs
                    .projects
                    .iter()
                    .filter(|p| p.ssh.is_none())
                    .nth(1)
                    .is_some(),
                |el| {
                    el.child(
                        p.button("change-project", self.t("切换项目", "Change project"))
                            .child(icon(DOWN, 14., p.sub))
                            .on_click(cx.listener(|ui, _, _, cx| ui.toggle_deployment_picker(cx))),
                    )
                },
            )
            .child(
                p.button(
                    "extension-project",
                    if open {
                        self.t("返回本地清单", "Local library")
                    } else {
                        self.t("项目投放…", "Deploy to project…")
                    },
                )
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if open {
                        ui.extensions.delivery.close();
                        cx.notify();
                    } else {
                        ui.open_project_extensions(id, cx);
                    }
                })),
            )
    }

    pub(super) fn select_all_mcp(&mut self, cx: &mut Context<Self>) {
        let delivery = &mut self.extensions.delivery;
        delivery.error = None;
        delivery.selected = self.prefs.extensions.mcp.servers.keys().cloned().collect();
        cx.notify();
    }

    pub(super) fn preview_selected_mcp(&mut self, cx: &mut Context<Self>) {
        if self.extensions.delivery.selected.is_empty() {
            self.show(
                self.t("请先选择 MCP 定义。", "Select MCP definitions first."),
                cx,
            );
            return;
        }
        match Source::selected(
            &self.prefs.extensions.mcp,
            &self.extensions.delivery.selected,
        ) {
            Ok(source) => self.inspect_deployment(source, cx),
            Err(issue) => {
                self.extensions.delivery.error = Some(issue);
                cx.notify();
            }
        }
    }

    fn project_mcp_selection(&self, p: Theme, cx: &Context<Self>) -> Div {
        let servers = &self.prefs.extensions.mcp.servers;
        let count = servers.len();
        if count == 0 {
            return text(
                self.t(
                    "请先在 MCP 页添加本地定义。",
                    "Add definitions on the MCP tab first.",
                ),
                13.,
                p.muted,
            );
        }
        let selected = &self.extensions.delivery.selected;
        let all = selected.len() == count;
        let title = format!("Claude MCP · .mcp.json ({}/{count})", selected.len());
        let actions = row()
            .flex_wrap()
            .gap(px(8.))
            .child(
                text(title, 14., p.text)
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                p.button(
                    "project-mcp-all",
                    if all {
                        self.t("清空选择", "Clear selection")
                    } else {
                        self.t("全选", "Select all")
                    },
                )
                .when(!all, |el| el.tooltip(p.tip("Ctrl+A")))
                .on_click(cx.listener(move |ui, _, _, cx| {
                    if all {
                        ui.extensions.delivery.selected.clear();
                        ui.extensions.delivery.error = None;
                        cx.notify();
                    } else {
                        ui.select_all_mcp(cx);
                    }
                })),
            )
            .child(
                p.button(
                    "project-mcp-preview",
                    self.t("预览 / 复查", "Preview / check"),
                )
                .when(selected.is_empty(), |el| el.opacity(0.5).cursor_default())
                .when(!selected.is_empty(), |el| {
                    el.bg(rgb(p.active))
                        .tooltip(p.tip("Ctrl+S"))
                        .on_click(cx.listener(|ui, _, _, cx| ui.preview_selected_mcp(cx)))
                }),
            );
        let items = col()
            .id("project-mcp-choices")
            .max_h(px(188.))
            .overflow_y_scroll()
            .border_1()
            .border_color(rgb(p.line))
            .rounded_md()
            .children(servers.iter().map(|(name, server)| {
                let checked = selected.contains(name);
                let key = name.clone();
                row()
                    .id(format!("deploy-mcp-{name}"))
                    .cursor_pointer()
                    .h(px(36.))
                    .flex_none()
                    .px(px(10.))
                    .gap(px(9.))
                    .when(checked, |el| el.bg(rgb(p.active)))
                    .hover(move |s| s.bg(rgb(p.hover)))
                    .child(
                        row()
                            .size(px(17.))
                            .flex_none()
                            .justify_center()
                            .rounded_sm()
                            .border_1()
                            .border_color(rgb(if checked { p.accent } else { p.muted }))
                            .when(checked, |el| el.child(icon(CHECK, 14., p.accent))),
                    )
                    .child(text(name, 13., p.text).flex_1().min_w_0().truncate())
                    .when_some(
                        self.extensions.delivery.mcp_checks.get(name),
                        |el, status| el.child(self.mcp_check_badge(*status, p)),
                    )
                    .child(
                        text(&server.command, 12., p.muted)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .on_click(cx.listener(move |ui, _, _, cx| {
                        let delivery = &mut ui.extensions.delivery;
                        delivery.error = None;
                        if !delivery.selected.remove(&key) {
                            delivery.selected.insert(key.clone());
                        }
                        cx.notify();
                    }))
            }));
        col().flex_none().gap(px(8.)).child(actions).child(items)
    }

    pub(super) fn project_extensions_page(&self, p: Theme, cx: &Context<Self>) -> Div {
        let mut panel = col()
            .flex_none()
            .gap(px(12.))
            .child(self.extension_target_card(p, cx));
        if let Some(selected) = self.extensions.delivery.picking {
            return panel.child(self.deployment_picker(selected, p, cx));
        }
        if self.extension_target().is_none() {
            return panel;
        }
        if let Some(review) = &self.extensions.delivery.review {
            return panel.child(self.deployment_review(review, p, cx));
        }
        if let Some(error) = self.extensions.delivery.error {
            let msg = match error {
                Issue::Format => self.t(
                    "现有 .mcp.json 格式不支持、含重复键或疑似敏感信息。未写入；仅支持非敏感 command 和 args。",
                    "Unsupported .mcp.json, duplicate keys or possible credentials. No write. Only non-sensitive command and args are supported.",
                ),
                Issue::Unsafe => self.t(
                    "请检查路径、链接、隐藏文件与 SKILL.md。仅支持 Windows 本地项目，不能投放到主目录或 .codex 等配置目录内。",
                    "Unsafe path, links, hidden files or invalid SKILL.md. Use a local project outside protected folders such as .codex, not the home directory.",
                ),
                Issue::Changed => self.t("目标或来源已变化，请重新预览。", "Source or target changed. Preview again."),
                Issue::Limit => self.t("超出限制：Skill 4 MiB / 128 项 / 6 层，MCP 256 KiB。", "Limits: Skill 4 MiB / 128 entries / 6 levels, MCP 256 KiB."),
                Issue::Io | Issue::Busy | Issue::Permission => self.t("无法安全访问目录或文件，请检查路径、权限和占用情况。", "Cannot safely access files. Check paths, permissions and locks."),
                Issue::Incomplete => self.t("投放或复查未完成，可能留下部分文件。请检查项目目录后重新预览。", "Deployment or verification failed. Inspect possible partial files before retrying."),
            };
            panel = panel.child(text(msg, 13., p.red));
        }
        panel = panel.child(text(self.t(
            "选择 MCP 定义后核对磁盘。合并仅补充缺项，不覆盖同名定义；Skill 只新建。文件一致不代表 CLI 已加载。",
            "Select MCP definitions to check disk. Merges add missing entries only. Skills are create-only. Matching files do not prove CLI activation.",
        ), 13., p.sub));
        panel = panel.child(self.project_mcp_selection(p, cx));
        panel = panel.child(text(self.t(
            "Skills · 选择目标会读取所选目录全部文件。仅选择已审阅且不含密钥的来源。",
            "Skills · Selecting a target reads every file in that skill. Use only reviewed sources without credentials.",
        ), 13., p.sub));
        if self.prefs.extensions.skills.is_empty() {
            panel = panel.child(text(
                self.t(
                    "请先导入本地 Skill 目录。",
                    "Import a local skill folder first.",
                ),
                13.,
                p.muted,
            ));
        }
        for dir in &self.prefs.extensions.skills {
            let label = dir.display().to_string();
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            panel = panel.child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .flex_none()
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.))
                            .child(text(name.into_owned(), 13., p.text).truncate())
                            .child(text(&label, 12., p.muted).truncate())
                            .id(format!("deploy-dir-{label}"))
                            .tooltip(p.tip(label.clone())),
                    )
                    .children([Agent::Claude, Agent::Agents].map(|agent| {
                        let source = dir.clone();
                        let label = match agent {
                            Agent::Claude => ".claude/skills",
                            Agent::Agents => ".agents/skills",
                        };
                        let status = self
                            .extensions
                            .delivery
                            .skill_checks
                            .get(&(dir.clone(), agent))
                            .copied();
                        p.button(format!("project-{label}-{}", dir.display()), label)
                            .when_some(status, |el, state| {
                                let (color, tip) = match state {
                                    Status::Missing => {
                                        (p.muted, self.t("上次检查：未安装", "Last check: missing"))
                                    }
                                    Status::Matches => (
                                        p.green,
                                        self.t("上次检查：磁盘一致", "Last check: files match"),
                                    ),
                                    Status::Differs => (
                                        p.red,
                                        self.t("上次检查：磁盘不同", "Last check: files differ"),
                                    ),
                                };
                                el.child(dot(color)).tooltip(p.tip(tip))
                            })
                            .on_click(cx.listener(move |ui, _, _, cx| {
                                ui.inspect_deployment(Source::Skill(source.clone(), agent), cx)
                            }))
                    })),
            );
        }
        panel
    }

    fn deployment_review(&self, review: &Review, p: Theme, cx: &Context<Self>) -> Div {
        let (status, color) = match review.status {
            Status::Missing
                if review
                    .mcp
                    .as_ref()
                    .is_some_and(|plan| plan.backup.is_some()) =>
            {
                (
                    self.t(
                        "可合并缺项 · 等待确认",
                        "Missing entries can be merged · awaiting approval",
                    ),
                    p.accent,
                )
            }
            Status::Missing => (
                self.t("目标不存在 · 等待确认", "Missing · awaiting approval"),
                p.accent,
            ),
            Status::Matches => (
                self.t(
                    "所选内容一致 · 未核实 CLI 是否加载",
                    "Selected items match · CLI activation not checked",
                ),
                p.green,
            ),
            Status::Differs => (
                self.t(
                    "目标已存在且内容不同，不会覆盖",
                    "Existing contents differ. Nothing will be overwritten.",
                ),
                p.red,
            ),
        };
        let mut panel = col()
            .flex_none()
            .gap(px(10.))
            .child(text(status, 14., color).font_weight(FontWeight::SEMIBOLD))
            .child(text(review.path.display().to_string(), 13., p.text));
        match &review.request.source {
            Source::Mcp(json) => {
                if let Some(plan) = &review.mcp {
                    panel = panel.child(
                        col()
                            .id("project-mcp-status")
                            .max_h(px(126.))
                            .overflow_y_scroll()
                            .children(plan.rows.iter().map(|(name, status)| {
                                let (label, color) = match status {
                                    Status::Matches => (self.t("已一致", "Matches"), p.green),
                                    Status::Differs => (self.t("同名冲突", "Name conflict"), p.red),
                                    Status::Missing => (self.t("未添加", "Missing"), p.accent),
                                };
                                row()
                                    .h(px(25.))
                                    .flex_none()
                                    .gap(px(9.))
                                    .child(text(name, 13., p.text).flex_1().min_w_0().truncate())
                                    .child(text(label, 13., color))
                            })),
                    );
                    if let Some(path) = &plan.backup {
                        let label = if review.status == Status::Matches {
                            self.t("原文件备份", "Original backup")
                        } else {
                            self.t("合并前将原样备份至", "Backup before merge")
                        };
                        panel =
                            panel.child(text(format!("{label}: {}", path.display()), 12., p.sub));
                    }
                }
                panel = panel
                    .child(text(
                        self.t(
                            "仅显示所选本地定义，不展示项目其他配置",
                            "Selected local definitions only. Other project settings are not shown.",
                        ),
                        13.,
                        p.sub,
                    ))
                    .child(mcp_json(json, p));
            }
            Source::Skill(dir, _) => {
                let listing = review
                    .files
                    .iter()
                    .map(|(key, bytes)| {
                        let path = key.display();
                        match bytes {
                            Some(data) => format!("{path}  ·  {} B", data.len()),
                            None => format!("{path}/"),
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("\n");
                panel = panel
                    .child(text(
                        format!("{}: {}", self.t("来源", "Source"), dir.display()),
                        13.,
                        p.sub,
                    ))
                    .child(mcp_json(&listing, p));
            }
        }
        if review.status == Status::Missing {
            panel = panel.child(text(self.t(
                "仅对可信项目和不含凭据的内容继续。CLI 后续可能执行这些定义，项目文件及备份可能被提交到 Git。",
                "Use trusted projects and content without credentials. A CLI may run these definitions. Files and backups may be committed to Git.",
            ), 13., p.red));
        }
        panel.child(
            row()
                .flex_wrap()
                .gap(px(8.))
                .justify_end()
                .child(
                    p.button("project-cancel", self.t("返回", "Back"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            ui.extensions.delivery.back();
                            cx.notify();
                        })),
                )
                .child(
                    p.button("project-refresh", self.t("重新检查", "Recheck"))
                        .on_click(cx.listener(|ui, _, _, cx| {
                            if let Some(review) = ui.extensions.delivery.review.take() {
                                ui.deploy_io(review.request, None, cx);
                            }
                        })),
                )
                .when(review.status == Status::Missing, |el| {
                    el.child(
                        p.primary("project-confirm-trusted")
                            .h(px(32.))
                            .text_size(px(13.))
                            .child(self.t(
                                "信任此项目和内容，确认写入",
                                "Trust project and content · write files",
                            ))
                            .on_click(cx.listener(|ui, _, _, cx| {
                                if let Some(review) = ui.extensions.delivery.review.take() {
                                    ui.deploy_io(review.request.clone(), Some(review), cx);
                                }
                            })),
                    )
                }),
        )
    }
}
