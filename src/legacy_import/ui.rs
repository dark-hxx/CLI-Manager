use super::{Issue, Plan, Summary, load_plan};
use crate::{
    settings::Section,
    style::{CHECK, FOLDER, Theme, col, icon, row, symbols, text},
    workspace::{Page, Workspace},
};
use gpui::{Context, Div, FontWeight, PathPromptOptions, prelude::*, px, rgb};
use std::path::PathBuf;

#[derive(Default)]
pub(crate) struct State {
    preview: Option<Box<Preview>>,
    issue: Option<Issue>,
    busy: bool,
    writing: bool,
    generation: u64,
    result: Option<Summary>,
}

struct Preview {
    directory: PathBuf,
    plan: Plan,
    summary: Summary,
    confirming: bool,
}

enum Update {
    Preview(Box<Preview>),
    Cancelled,
}

impl State {
    pub(crate) fn blur(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.preview = None;
        self.issue = None;
        self.busy = false;
        self.writing = false;
        self.result = None;
    }

    pub(crate) fn busy(&self) -> bool {
        self.busy || self.writing
    }

    fn loading(&self) -> bool {
        self.busy
    }

    fn writing(&self) -> bool {
        self.writing
    }

    fn start_write(&mut self) {
        self.writing = true;
    }

    fn cancel_write(&mut self) {
        self.writing = false;
    }

    pub(crate) fn preview_open(&self) -> bool {
        self.preview.is_some()
    }

    fn begin(&mut self) -> u64 {
        self.blur();
        self.busy = true;
        self.generation
    }

    fn finish(&mut self, generation: u64, result: Result<Update, Issue>) {
        if !self.busy || generation != self.generation {
            return;
        }
        self.busy = false;
        match result {
            Err(issue) => self.issue = Some(issue),
            Ok(Update::Preview(preview)) => self.preview = Some(preview),
            Ok(Update::Cancelled) => {}
        }
    }

    pub(crate) fn complete(&mut self, summary: Summary) {
        self.busy = false;
        self.writing = false;
        self.preview = None;
        self.issue = None;
        self.result = Some(summary);
    }

    pub(crate) fn fail(&mut self, issue: Issue) {
        self.busy = false;
        self.writing = false;
        self.preview = None;
        self.result = None;
        self.issue = Some(issue);
    }
}

impl Workspace {
    pub(crate) fn pick_cli_manager_import(&mut self, cx: &mut Context<Self>) {
        if self.picking || self.restoring || self.backups.busy() || self.history_writing() {
            return;
        }
        self.reset_input();
        self.section = Section::Backup;
        let generation = self.backups.legacy.begin();
        self.picking = true;
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(
                self.t(
                    "选择旧版 CLI-Manager 的数据目录",
                    "Choose the legacy CLI-Manager data folder",
                )
                .into(),
            ),
        });
        cx.spawn(async move |this, cx| {
            let result = selected.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if ui.page != Page::Settings || ui.section != Section::Backup {
                    ui.backups.legacy.blur();
                    return;
                }
                let path = match result {
                    Ok(Ok(Some(paths))) => paths.into_iter().next(),
                    Ok(Ok(None)) => None,
                    _ => {
                        ui.backups.legacy.finish(generation, Err(Issue::Location));
                        return;
                    }
                };
                let Some(path) = path else {
                    ui.backups.legacy.finish(generation, Ok(Update::Cancelled));
                    return;
                };
                ui.start_cli_manager_preview(path, false, generation, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn import_default_cli_manager(&mut self, cx: &mut Context<Self>) {
        let Some(path) = crate::legacy_import::default_directory() else {
            self.backups.legacy.fail(Issue::HomeUnavailable);
            cx.notify();
            return;
        };
        self.import_default_cli_manager_path(cx, path);
    }

    pub(crate) fn import_default_cli_manager_path(
        &mut self,
        cx: &mut Context<Self>,
        path: PathBuf,
    ) {
        if self.picking || self.restoring || self.backups.busy() || self.history_writing() {
            return;
        }
        self.navigate(Page::Settings, cx);
        self.section = Section::Backup;
        let generation = self.backups.legacy.begin();
        self.start_cli_manager_preview(path, true, generation, cx);
        cx.notify();
    }

    fn start_cli_manager_preview(
        &mut self,
        path: PathBuf,
        default_location: bool,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.prefs.clone();
        let task = cx.background_spawn(async move {
            let plan = load_plan(&path).map_err(|issue| match issue {
                Issue::Location if default_location => Issue::DefaultLocation,
                other => other,
            })?;
            let summary = plan.preview(&snapshot)?;
            Ok(Update::Preview(Box::new(Preview {
                directory: path,
                plan,
                summary,
                confirming: false,
            })))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.backups.legacy.finish(generation, result);
                cx.notify();
            });
        })
        .detach();
    }

    fn accept_cli_manager_import(&mut self, cx: &mut Context<Self>) {
        if self.picking || self.history_writing() || self.restoring {
            return;
        }
        let Some(preview) = self.backups.legacy.preview.as_ref() else {
            return;
        };
        if !preview.confirming {
            return;
        }
        let plan = preview.plan.clone();
        let (replacement, summary) = match plan.apply(&self.prefs) {
            Ok(result) => result,
            Err(issue) => {
                self.backups.legacy.fail(issue);
                cx.notify();
                return;
            }
        };
        self.backups.legacy.start_write();
        if !self.commit_cli_manager_import(replacement, summary, cx) {
            self.backups.legacy.cancel_write();
        }
        cx.notify();
    }

    pub(crate) fn finish_cli_manager_import(
        &mut self,
        replacement: crate::model::Settings,
        summary: Summary,
        success: bool,
        cx: &mut Context<Self>,
    ) {
        self.restoring = false;
        if !success {
            self.backups.legacy.fail(Issue::Write);
            self.show(
                self.t(
                    "导入失败，当前工作区未更改。请检查配置目录和存储状态。",
                    "Import failed. The workspace is unchanged. Check storage and retry.",
                ),
                cx,
            );
            cx.notify();
            return;
        }
        self.prefs = replacement;
        self.resolve_appearance();
        self.sessions.blur();
        self.templates.blur();
        let added = summary.clone();
        let message = format!(
            "{} {} {} {} {} {}",
            self.t("已导入项目", "Imported projects"),
            added.projects_added,
            self.t("目录", "folders"),
            added.folders_added,
            self.t("模板", "templates"),
            added.templates_added
        );
        let message = if added.paths_restored > 0 {
            format!(
                "{message} · {} {}",
                self.t("补回 PATH", "PATH restored"),
                added.paths_restored
            )
        } else {
            message
        };
        self.backups.legacy.complete(summary);
        self.show(message, cx);
        cx.notify();
    }

    fn cli_manager_issue(&self, issue: Issue) -> String {
        match issue {
            Issue::Location => self.t(
                "请选择本机旧版数据目录，目录中应包含 cli-manager.db。不支持链接和网络路径。",
                "Choose the local legacy data folder containing cli-manager.db. Links and network paths are not supported.",
            )
            .to_owned(),
            Issue::DefaultLocation => match crate::legacy_import::default_directory() {
                Some(path) => {
                    let template = self.t(
                        "默认数据目录 {} 中未找到可用的 cli-manager.db。请确认旧版 CLI-Manager 已在此电脑上运行过，或选择其他目录。",
                        "No usable cli-manager.db was found in the default data folder {}. Make sure legacy CLI-Manager has run on this PC, or choose another folder.",
                    );
                    template.replacen("{}", &path.display().to_string(), 1)
                }
                None => self
                    .t(
                        "无法确定当前用户的主目录，请选择旧版数据目录。",
                        "Cannot determine the current user's home folder. Choose the legacy data folder.",
                    )
                    .to_owned(),
            },
            Issue::HomeUnavailable => self
                .t(
                    "无法确定当前用户的主目录，请选择旧版数据目录。",
                    "Cannot determine the current user's home folder. Choose the legacy data folder.",
                )
                .to_owned(),
            Issue::Database => self.t(
                "无法读取旧版数据库，文件可能损坏、正被写入或版本不兼容。",
                "Cannot read the legacy database. It may be damaged, in use or unsupported.",
            )
            .to_owned(),
            Issue::TooLarge => self.t(
                "旧版数据库超过 2 GiB 上限，未读取任何工作区数据。",
                "The legacy database exceeds the 2 GiB limit. No workspace data was read.",
            )
            .to_owned(),
            Issue::Write => self.t(
                "导入失败，当前工作区未更改。原配置可能已另存，请检查存储权限和空间。",
                "Import failed and the workspace is unchanged. A prior copy may exist; check storage permissions and free space.",
            )
            .to_owned(),
        }
    }

    fn import_counts(&self, p: Theme, label: &'static str, added: usize, existing: usize) -> Div {
        row()
            .h(px(26.))
            .child(text(label, 13., p.text).flex_1())
            .child(
                text(
                    format!("+{added}"),
                    13.,
                    if added > 0 { p.green } else { p.sub },
                )
                .w(px(62.))
                .text_right(),
            )
            .child(
                text(
                    format!("{} {existing}", self.t("已存在", "existing")),
                    13.,
                    p.sub,
                )
                .w(px(112.))
                .text_right(),
            )
    }

    fn legacy_preview(&self, preview: &Preview, p: Theme, cx: &Context<Self>) -> Div {
        let summary = &preview.summary;
        let path = preview.directory.display().to_string();
        let mut skipped = Vec::new();
        if summary.skipped_ssh > 0 {
            skipped.push(format!(
                "{} {}",
                self.t("SSH 项目", "SSH projects"),
                summary.skipped_ssh
            ));
        }
        if summary.skipped_wsl > 0 {
            skipped.push(format!(
                "{} {}",
                self.t(
                    "未找到默认发行版的 WSL 项目",
                    "WSL projects without a default distribution"
                ),
                summary.skipped_wsl
            ));
        }
        if summary.skipped_invalid > 0 {
            skipped.push(format!(
                "{} {}",
                self.t("无效记录", "invalid records"),
                summary.skipped_invalid
            ));
        }
        if summary.skipped_settings > 0 {
            skipped.push(format!(
                "{} {}",
                self.t("未映射的启动配置", "unmapped launch settings"),
                summary.skipped_settings
            ));
        }
        if summary.skipped_templates > 0 {
            skipped.push(format!(
                "{} {}",
                self.t("失去项目作用域的模板", "templates without a project"),
                summary.skipped_templates
            ));
        }
        let writing = self.backups.legacy.writing();
        let can_import = !self.picking
            && !self.restoring
            && !writing
            && self.workspace_writable()
            && !self.history_writing();
        let mut panel = card(p)
            .child(
                row()
                    .gap(px(8.))
                    .child(icon(FOLDER, 16., p.accent))
                    .child(
                        text(self.t("导入预览", "Import preview"), 14., p.text)
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(self.t("仅工作区", "Workspace only"))),
            )
            .child(
                text(path, 12., p.sub)
                    .truncate()
                    .id("legacy-import-source")
                    .tooltip(p.tip(preview.directory.display().to_string())),
            )
            .child(self.import_counts(
                p,
                self.t("项目", "Projects"),
                summary.projects_added,
                summary.projects_existing,
            ))
            .child(self.import_counts(
                p,
                self.t("目录", "Folders"),
                summary.folders_added,
                summary.folders_existing,
            ))
            .child(self.import_counts(
                p,
                self.t("命令模板", "Command templates"),
                summary.templates_added,
                summary.templates_existing,
            ));
        if summary.paths_restored > 0 {
            panel = panel.child(
                text(
                    format!(
                        "{} {}",
                        self.t(
                            "补回已有项目丢失的 PATH 环境变量：",
                            "Existing projects whose missing PATH will be restored:",
                        ),
                        summary.paths_restored
                    ),
                    12.,
                    p.green,
                )
                .line_height(px(18.)),
            );
        }
        if summary.appearance_imported {
            panel = panel.child(
                row()
                    .h(px(26.))
                    .child(
                        text(
                            self.t("界面外观与侧栏布局", "Appearance & sidebar layout"),
                            13.,
                            p.text,
                        )
                        .flex_1(),
                    )
                    .child(
                        text(
                            self.t("将同步主题、字体与密度", "Will sync theme, font & density"),
                            12.,
                            p.green,
                        )
                        .text_right(),
                    ),
            );
        }
        if !skipped.is_empty() {
            panel = panel.child(
                text(
                    format!(
                        "{} {}",
                        self.t("未导入", "Not imported"),
                        skipped.join(" · ")
                    ),
                    12.,
                    p.muted,
                )
                .line_height(px(18.)),
            );
        }
        if summary.skipped_settings > 0 {
            panel = panel.child(
                text(
                    self.t(
                        "凭据、系统保留变量和无法安全表达的启动配置已过滤；供应商绑定、代理、Worktree 和外部 CLI 配置不在此次导入范围。",
                        "Credentials, reserved variables and launch settings that cannot be mapped safely were filtered out. Provider bindings, proxies, Worktree settings and external CLI files are outside this import.",
                    ),
                    12.,
                    p.sub,
                )
                .line_height(px(18.)),
            );
        }
        if summary.skipped_invalid > 0 {
            panel = panel.child(
                text(
                    self.t(
                        "本机目录不存在、属于链接或网络路径，以及名称或记录无效的条目不会导入。WSL 目录会保留并写明发行版，在打开终端时检查。",
                        "Entries with missing local folders, links or network paths, invalid names or malformed records are not imported. WSL folders are kept with their distribution and checked when a terminal opens.",
                    ),
                    12.,
                    p.sub,
                )
                .line_height(px(18.)),
            );
        }
        if summary.limited {
            panel = panel.child(text(
                self.t(
                    "旧库超过单表 20,000 条上限，超出部分未导入。",
                    "The legacy database exceeded the 20,000-row table limit; additional rows were not imported.",
                ),
                12.,
                p.red,
            ));
        }
        if !can_import {
            let message = if writing {
                self.t("正在写入导入结果…", "Writing imported data…")
            } else {
                self.t(
                    "请等待后台操作完成并确认工作区可写。",
                    "Wait for pending jobs and make sure the workspace is writable.",
                )
            };
            panel = panel.child(text(message, 13., p.sub));
        } else if preview.confirming {
            panel = panel.child(
                text(
                    self.t(
                        "确认导入？会先另存当前 workspace.json，再原子写入；已有项目、目录和模板不会被覆盖。",
                        "Import now? The current workspace.json is copied aside before an atomic write. Existing projects, folders and templates are kept.",
                    ),
                    13.,
                    p.red,
                )
                .font_weight(FontWeight::MEDIUM),
            );
        }
        let locked = self.restoring || writing;
        let actions = row().gap(px(8.)).justify_end().child(
            p.button("legacy-import-cancel", self.t("取消", "Cancel"))
                .when(!locked, |element| {
                    element.on_click(cx.listener(|ui, _, _, cx| {
                        ui.backups.legacy.blur();
                        cx.notify();
                    }))
                })
                .when(locked, |element| element.opacity(0.45).cursor_default()),
        );
        panel.child(if preview.confirming {
            actions.child(
                p.primary("legacy-import-confirm")
                    .h(px(32.))
                    .text_size(px(13.))
                    .child(self.t("确认导入", "Confirm import"))
                    .when(can_import, |element| {
                        element
                            .on_click(cx.listener(|ui, _, _, cx| ui.accept_cli_manager_import(cx)))
                    })
                    .when(!can_import, |element| {
                        element.opacity(0.45).cursor_default()
                    }),
            )
        } else {
            actions.child(
                p.button(
                    "legacy-import-review",
                    self.t("导入此数据…", "Import this data…"),
                )
                .when(can_import, |element| {
                    element.on_click(cx.listener(|ui, _, _, cx| {
                        if let Some(preview) = &mut ui.backups.legacy.preview {
                            preview.confirming = true;
                            cx.notify();
                        }
                    }))
                })
                .when(!can_import, |element| {
                    element.opacity(0.45).cursor_default()
                }),
            )
        })
    }

    pub(crate) fn cli_manager_import_card(&self, p: Theme, cx: &Context<Self>) -> Div {
        let legacy = &self.backups.legacy;
        let loading = legacy.loading();
        let writing = legacy.writing();
        let unavailable = self.backups.busy() || self.picking || self.restoring;
        let default_dir = crate::legacy_import::default_directory();
        let mut panel = card(p)
            .child(
                row()
                    .gap(px(8.))
                    .child(p.status(symbols::DATA, 16., p.accent))
                    .child(
                        text(
                            self.t(
                                "从旧版 CLI-Manager 导入",
                                "Import from legacy CLI-Manager",
                            ),
                            14.,
                            p.text,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(p.badge(self.t("单向", "One-way"))),
            )
            .child(
                text(
                    self.t(
                        "默认读取旧版 CLI-Manager 安装版的数据目录（用户主目录下的 .cli-manager，内含 cli-manager.db）；便携版或改过目录时请选择其他目录。可导入项目、目录、图标颜色、折叠/置顶状态、命令模板，以及可安全映射的参数、环境变量和本地启动命令；空工作区首次导入时还会同步主题、字体和侧栏密度。不会导入历史对话、供应商密钥、代理、计费日志或 Worktree 设置。",
                        "Reads the legacy CLI-Manager installed default data folder (.cli-manager under your home folder, containing cli-manager.db); choose another folder for portable or relocated data. Imports projects, folders, icons/colors, collapse/pin state, command templates and safely mapped arguments, environment variables and local startup commands; first-time import into an empty workspace also syncs theme, font and sidebar density. Conversation history, provider keys, proxies, billing logs and Worktree settings are excluded.",
                    ),
                    12.,
                    p.sub,
                )
                .line_height(px(18.)),
            );
        if let Some(default_dir) = &default_dir {
            let path = default_dir.display().to_string();
            panel = panel.child(
                row()
                    .gap(px(8.))
                    .child(text(self.t("默认目录", "Default folder"), 12., p.muted).flex_none())
                    .child(
                        row()
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .px(px(10.))
                            .bg(rgb(p.bg))
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(p.line))
                            .id("legacy-import-default")
                            .tooltip(p.tip(path.clone()))
                            .child(text(path, 12., p.sub).truncate().flex_1().min_w_0()),
                    ),
            );
        }
        if loading {
            panel = panel.child(text(
                self.t("正在读取旧版数据…", "Reading legacy data…"),
                13.,
                p.sub,
            ));
        } else if let Some(preview) = &legacy.preview {
            return col()
                .flex_none()
                .gap(px(10.))
                .child(panel)
                .child(self.legacy_preview(preview, p, cx));
        } else if writing {
            panel = panel.child(text(
                self.t("正在写入导入结果…", "Writing imported data…"),
                13.,
                p.sub,
            ));
        } else if let Some(issue) = legacy.issue {
            panel =
                panel.child(text(self.cli_manager_issue(issue), 13., p.red).line_height(px(18.)));
        } else if let Some(summary) = &legacy.result {
            let label = format!(
                "{} {} · {} {} · {} {}",
                self.t("已导入项目", "Projects imported"),
                summary.projects_added,
                self.t("目录", "folders"),
                summary.folders_added,
                self.t("模板", "templates"),
                summary.templates_added
            );
            panel = panel.child(
                row()
                    .gap(px(8.))
                    .child(icon(CHECK, 16., p.green))
                    .child(text(label, 13., p.green)),
            );
            if summary.skipped_total() > 0 || summary.limited {
                panel = panel.child(text(
                    format!(
                        "{} {}",
                        self.t("跳过或未映射", "Skipped or unmapped"),
                        summary.skipped_total()
                    ),
                    12.,
                    p.muted,
                ));
            }
        }
        let mut actions = row().gap(px(8.)).justify_end().child(
            p.button(
                "import-cli-manager",
                self.t("选择其他目录…", "Choose another folder…"),
            )
            .when(!unavailable, |element| {
                element.on_click(cx.listener(|ui, _, _, cx| ui.pick_cli_manager_import(cx)))
            })
            .when(unavailable, |element| {
                element.opacity(0.45).cursor_default()
            }),
        );
        if default_dir.is_some() {
            actions = actions.child(
                p.primary("import-cli-manager-default")
                    .child(self.t("使用默认目录…", "Use default folder…"))
                    .when(!unavailable, |element| {
                        element
                            .on_click(cx.listener(|ui, _, _, cx| ui.import_default_cli_manager(cx)))
                    })
                    .when(unavailable, |element| {
                        element.opacity(0.45).cursor_default()
                    }),
            );
        }
        panel.child(actions)
    }
}

fn card(p: Theme) -> Div {
    col()
        .flex_none()
        .gap(px(10.))
        .p(px(16.))
        .rounded_lg()
        .bg(rgb(p.panel))
        .border_1()
        .border_color(rgb(p.line))
}

#[test]
fn leaving_settings_invalidates_pending_legacy_imports() {
    let mut state = State::default();
    let first = state.begin();
    state.blur();
    let next = state.begin();
    state.finish(first, Ok(Update::Cancelled));
    assert!(state.busy() && state.result.is_none());
    state.finish(next, Ok(Update::Cancelled));
    state.start_write();
    assert!(state.busy() && state.writing() && !state.loading());
    state.cancel_write();
    assert!(!state.busy());
    state.complete(Summary::default());
    assert!(state.result.is_some());
    state.blur();
    assert!(!state.busy() && state.result.is_none());
}
