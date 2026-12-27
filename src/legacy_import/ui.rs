use super::{Issue, Summary, load_plan};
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
    replacement: crate::model::Settings,
    revision: Option<u64>,
    has_preferences: bool,
    sync_preferences: bool,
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
                ui.start_cli_manager_preview(path, false, true, generation, cx);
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
        self.start_cli_manager_preview(path, true, true, generation, cx);
        cx.notify();
    }

    fn start_cli_manager_preview(
        &mut self,
        path: PathBuf,
        default_location: bool,
        sync_preferences: bool,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        let snapshot = self.prefs.clone();
        let revision = self.workspace_revision();
        let task = cx.background_spawn(async move {
            let plan = load_plan(&path).map_err(|issue| match issue {
                Issue::Location if default_location => Issue::DefaultLocation,
                other => other,
            })?;
            let has_preferences = plan.has_preferences();
            let (replacement, summary) = plan.apply(&snapshot, sync_preferences)?;
            Ok(Update::Preview(Box::new(Preview {
                directory: path,
                revision,
                has_preferences,
                sync_preferences,
                replacement,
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
        if preview.revision != self.workspace_revision() {
            let path = preview.directory.clone();
            let sync = preview.sync_preferences;
            let generation = self.backups.legacy.begin();
            self.start_cli_manager_preview(path, false, sync, generation, cx);
            self.show(
                self.t(
                    "工作区已更改，请重新核对预览。",
                    "Workspace changed. Review the updated preview.",
                ),
                cx,
            );
            return;
        }
        let replacement = preview.replacement.clone();
        let summary = preview.summary.clone();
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
        self.sync_external_hooks(cx);
        self.refresh_hook_status(cx);
        self.catalog = Default::default();
        self.prices = Default::default();
        self.sessions.blur();
        self.templates.blur();
        let mut message = self.import_result(&summary);
        if summary.paths_restored > 0 {
            message.push_str(&format!(
                " · {} {}",
                self.t("补回 PATH", "PATH restored"),
                summary.paths_restored
            ));
        }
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

    fn import_result(&self, summary: &Summary) -> String {
        let mut label = format!(
            "{} {} · {} {} · {} {}",
            self.t("已导入项目", "Projects imported"),
            summary.projects_added,
            self.t("目录", "Folders"),
            summary.folders_added,
            self.t("模板", "Templates"),
            summary.templates_added
        );
        if summary.preferences_imported {
            label.push_str(self.t(" · 已同步设置", " · Preferences applied"));
        }
        label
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
        if summary.settings_invalid {
            skipped.push(
                self.t(
                    "部分设置或文件不可用",
                    "Some settings or files are unavailable",
                )
                .to_owned(),
            );
        }
        for (count, label) in [
            (
                summary.skipped_preferences,
                self.t("不兼容的偏好", "incompatible preferences"),
            ),
            (
                summary.skipped_providers,
                self.t("供应商、密钥或绑定", "providers, keys or bindings"),
            ),
        ] {
            if count > 0 {
                skipped.push(format!("{label} {count}"));
            }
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
        if summary.providers_added + summary.providers_existing > 0 {
            panel = panel.child(self.import_counts(
                p,
                self.t("供应商", "Providers"),
                summary.providers_added,
                summary.providers_existing,
            ));
        }
        if summary.prices_added + summary.prices_existing > 0 {
            panel = panel.child(self.import_counts(
                p,
                self.t("模型价格", "Model prices"),
                summary.prices_added,
                summary.prices_existing,
            ));
        }
        if summary.keys_added + summary.ignored_added > 0 {
            panel = panel.child(text(
                format!(
                    "{} {} · {} {}",
                    self.t("本机加密密钥", "Locally encrypted keys"),
                    summary.keys_added,
                    self.t("新增忽略路径", "New ignored paths"),
                    summary.ignored_added
                ),
                12.,
                p.sub,
            ));
        }
        if preview.has_preferences {
            let sync = preview.sync_preferences;
            let path = preview.directory.clone();
            let label = if sync {
                self.t(
                    "导入旧版设置（覆盖对应项）",
                    "Apply legacy preferences (replace matching settings)",
                )
            } else {
                self.t("保留当前设置", "Keep current preferences")
            };
            panel = panel.child(
                row()
                    .gap(px(10.))
                    .child(text(label, 13., p.text).flex_1())
                    .child(
                        p.button(
                            "legacy-preferences",
                            if sync {
                                self.t("保留当前设置", "Keep current")
                            } else {
                                self.t("导入旧版设置", "Apply legacy")
                            },
                        )
                        .when(can_import, |button| {
                            button.on_click(cx.listener(move |ui, _, _, cx| {
                                let generation = ui.backups.legacy.begin();
                                ui.start_cli_manager_preview(
                                    path.clone(),
                                    false,
                                    !sync,
                                    generation,
                                    cx,
                                );
                                cx.notify();
                            }))
                        }),
                    ),
            );
            if sync {
                panel = panel.child(
                    text(self.t(
                        "包括外观、终端、布局、快捷键、Shell、通知渠道、历史来源、代理等兼容偏好；不会应用旧版当前供应商为工作区默认。",
                        "Includes appearance, terminal, layout, shortcuts, shells, notifications, history locations and proxies; legacy current providers are not applied as workspace defaults.",
                    ), 12., p.sub).line_height(px(18.)),
                );
            }
            if summary.auto_naming {
                panel = panel.child(text(self.t(
                    "将启用历史智能命名。打开符合条件的会话时会向供应商发送首条输入，可能产生费用。",
                    "Smart naming will send the first prompt of eligible sessions to the provider when opened. Charges may apply.",
                ), 12., p.red).line_height(px(18.)));
            }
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
                        "已跳过含凭据的启动参数、系统保留变量或不兼容的启动配置。",
                        "Skipped launch arguments with secrets, reserved variables or incompatible launch options.",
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
                        "确认导入？会先备份工作区，再写入预览中的配置。已有项目保留，可补齐缺失的绑定和忽略路径。",
                        "Import now? A backup is saved first. Existing projects are kept and missing bindings and ignored paths can be added.",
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
                        "默认读取主目录下的 .cli-manager，也可选择其他数据目录。合并本地项目、目录、模板、模型价格和供应商。兼容的密钥与代理凭据由本机加密。",
                        "Choose the default .cli-manager folder or another data folder. Merge local projects, folders, templates, prices and providers. Compatible keys and proxy credentials are encrypted locally.",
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
            let label = self.import_result(summary);
            panel = panel.child(
                row()
                    .gap(px(8.))
                    .child(icon(CHECK, 16., p.green))
                    .child(text(label, 13., p.green)),
            );
            if summary.providers_added + summary.prices_added + summary.ignored_added > 0 {
                panel = panel.child(text(
                    format!(
                        "{} {} · {} {} · {} {}",
                        self.t("供应商", "Providers"),
                        summary.providers_added,
                        self.t("模型价格", "Model prices"),
                        summary.prices_added,
                        self.t("忽略路径", "Ignored paths"),
                        summary.ignored_added
                    ),
                    12.,
                    p.sub,
                ));
            }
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
