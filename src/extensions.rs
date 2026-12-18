//! 本地清单保存定义和路径引用；项目投放必须另行预览和信任确认，不执行扩展。
mod catalog;
mod controls;
mod deploy;
mod editor;
mod github;
mod local;
mod merge;
mod native;
mod order;
mod project;
mod records;
pub(crate) use deploy::Issue as ConfigIssue;
pub use local::Library;

pub(crate) fn lock_cli_directory(path: &Path) -> Result<Vec<std::fs::File>, ConfigIssue> {
    deploy::lock_root(path, false)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn lock_cli_publish_directory(path: &Path) -> Result<Vec<std::fs::File>, ConfigIssue> {
    let mut held = lock_cli_directory(path)?;
    // 先获得不共享删除的发布句柄，再释放末级只读锁。父链始终固定。
    *held.last_mut().ok_or(ConfigIssue::Unsafe)? = deploy::publish_parent(path)?;
    Ok(held)
}

// 复用投放清单的目录锁与独占写回；调用方只允许固定的本机 CLI 配置文件名。
pub(crate) fn inspect_cli_config(path: &Path) -> Result<Option<Vec<u8>>, ConfigIssue> {
    let _parents = deploy::lock_root(&native::lock_anchor(path)?, false)?;
    // 托管 profile 包含合并后的两份供应商文档和 CLI 保存的状态，不是待编辑的 Hook 文件。
    let limit = if path
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.starts_with("fardock-p-") && s.ends_with(".config.toml"))
    {
        CODEX_PROFILE_LIMIT
    } else {
        local::MAX_BYTES
    };
    deploy::exists(path)?
        .then(|| deploy::read_file(path, limit))
        .transpose()
}

pub(crate) const CODEX_PROFILE_LIMIT: usize = 4 * 1024 * 1024;
#[cfg(target_os = "macos")]
pub(crate) const NATIVE_CONFIG_LIMIT: usize = local::MAX_BYTES;

pub(crate) fn apply_cli_config(
    path: &Path,
    before: Option<&[u8]>,
    after: &[u8],
    backup: &Path,
) -> Result<(), ConfigIssue> {
    let anchor = native::lock_anchor(path)?;
    let _parents = deploy::lock_root(&anchor, false)?;
    #[cfg(target_os = "macos")]
    let parent = {
        let dir = path.parent().ok_or(ConfigIssue::Unsafe)?;
        let offset = if dir == anchor {
            0
        } else if anchor.parent() == Some(dir) {
            1
        } else {
            return Err(ConfigIssue::Unsafe);
        };
        _parents
            .iter()
            .rev()
            .nth(offset)
            .ok_or(ConfigIssue::Unsafe)?
    };
    if after.len() > local::MAX_BYTES {
        return Err(ConfigIssue::Limit);
    }
    if let Some(original) = before {
        merge::replace_with_backup(
            path,
            original,
            after,
            backup,
            #[cfg(target_os = "macos")]
            parent,
        )
    } else {
        #[cfg(not(target_os = "macos"))]
        deploy::write_new(path, after)?;
        #[cfg(target_os = "macos")]
        deploy::write_new_at(parent, path.file_name().ok_or(ConfigIssue::Unsafe)?, after)?;
        if deploy::read_file(path, local::MAX_BYTES)? != after {
            return Err(ConfigIssue::Incomplete);
        }
        Ok(())
    }
}
pub(crate) use local::local_path;
use local::{Issue, Manifest};

use crate::{
    settings::Section,
    style::*,
    workspace::{Page, Workspace},
};
use gpui::{Div, FontWeight, PathPromptOptions, div, prelude::*, px, rgb};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub(crate) fn local_metadata(path: &Path) -> Option<std::fs::Metadata> {
    local::plain_path(path).ok()
}

/// 在读取路径前排除 UNC、映射网络盘和非普通目录链。
pub(crate) fn local_drive_metadata(path: &Path) -> Option<std::fs::Metadata> {
    #[cfg(windows)]
    {
        use std::path::{Component, Prefix};
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(Component::Prefix(prefix)) = path.components().next() else {
            return None;
        };
        let Prefix::Disk(letter) = prefix.kind() else {
            return None;
        };
        let root = [letter as u16, b':' as u16, b'\\' as u16, 0];
        // SAFETY: 以 NUL 结尾的卷根。仅允许可移动、本地及 RAM 盘。
        if !matches!(unsafe { GetDriveTypeW(root.as_ptr()) }, 2 | 3 | 6) {
            return None;
        }
    }
    local_metadata(path)
}

#[derive(Default)]
pub struct Extensions {
    skills: bool,
    pub(crate) busy: bool,
    delivery: project::Delivery,
    epoch: u64,
    editor: Option<editor::McpEditor>,
    github: Option<github::Dialog>,
    preview: Option<Preview>,
    status: BTreeMap<PathBuf, bool>,
    discovered: Vec<PathBuf>,
    picked: BTreeSet<PathBuf>,
    query: crate::find::Line,
    searching: bool,
    removing: Option<catalog::Removal>,
    detail: Option<(PathBuf, String)>,
    native: controls::Native,
    selected: Option<order::Item>,
    scroll: gpui::ScrollHandle,
    leave: Option<Destination>,
}

#[derive(Clone, Copy)]
enum Destination {
    Settings(Option<Section>),
    Library(bool),
    Project,
}

impl Extensions {
    pub(crate) fn publishing(&self) -> bool {
        self.native.writing || self.github.as_ref().is_some_and(github::Dialog::publishing)
    }

    pub(crate) fn blur(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.delivery = Default::default();
        self.native = Default::default();
        self.clear_drafts();
    }

    fn clear_drafts(&mut self) {
        self.github = None;
        self.editor = None;
        self.preview = None;
        self.discovered.clear();
        self.picked.clear();
        self.query = Default::default();
        self.searching = false;
        self.removing = None;
        self.detail = None;
        self.selected = None;
        self.leave = None;
        self.scroll = Default::default();
        self.native.review = None;
    }
}

enum Preview {
    Import {
        text: String,
        incoming: Manifest,
    },
    Library(String),
    Native {
        index: usize,
        result: Result<native::Projection, ConfigIssue>,
    },
}

fn mcp_json(json: &str, p: Theme) -> gpui::Stateful<Div> {
    div()
        .id("mcp-preview-text")
        .max_h(px(310.))
        .overflow_scroll()
        .bg(rgb(p.bg))
        .p(px(12.))
        .rounded_md()
        .child(
            text(json, 13., p.text)
                .font_family(crate::platform::CODE_FONT)
                .whitespace_nowrap(),
        )
}

#[derive(Clone, Copy)]
enum Pick {
    Manifest,
    Skill,
    Collection,
}

enum Update {
    Preview(Preview),
    Exported,
    Skills(Vec<PathBuf>),
    Discovered(Vec<PathBuf>),
    Refreshed(BTreeMap<PathBuf, bool>),
    Open(PathBuf),
    Detail(PathBuf, String),
}

impl Workspace {
    fn extension_error(&mut self, issue: Issue, cx: &mut Context<Self>) {
        let message = match issue {
            Issue::Invalid => self.t(
                "请选择非链接的本地路径；MCP 只接受不含敏感参数的 command 和 args。",
                "Use a local path without links and only non-sensitive command and args.",
            ),
            Issue::Limit => self.t(
                "超出限制：JSON 或 SKILL.md 预览 256 KiB，每类最多 128 项，扫描最多 512 个子项。",
                "Limits: 256 KiB JSON or SKILL.md preview, 128 entries per type, 512 directory entries.",
            ),
            Issue::Conflict => self.t(
                "同名 MCP 已存在，未导入。请先移除冲突项。",
                "Duplicate MCP name. Remove conflicting entries first.",
            ),
            Issue::Missing => self.t(
                "未找到可用的 SKILL.md，请检查目录或链接。",
                "No regular SKILL.md found. Check the folder and links.",
            ),
            Issue::Exists => self.t(
                "不会覆盖已有文件，请选择新文件名。",
                "Existing files are not replaced. Choose a new name.",
            ),
            Issue::Io => self.t(
                "无法打开选择器或读写本地文件。",
                "Unable to open picker or access local file.",
            ),
        };
        self.show(message, cx);
    }

    fn extension_update(&mut self, change: Update, cx: &mut Context<Self>) -> Result<(), Issue> {
        match change {
            Update::Preview(preview) => self.extensions.preview = Some(preview),
            Update::Exported => self.show(self.t("已导出 MCP 清单", "MCP manifest exported"), cx),
            Update::Discovered(found) => {
                if found.is_empty() {
                    self.show(
                        self.t(
                            "所选目录的直接子目录中没有 Skill",
                            "No skills in immediate subfolders",
                        ),
                        cx,
                    );
                }
                self.extensions.picked.clear();
                self.extensions.discovered = found;
            }
            Update::Refreshed(status) => {
                self.extensions.detail = None;
                self.extensions.status = status;
                self.show(self.t("已更新目录状态", "Folder status refreshed"), cx);
            }
            Update::Skills(paths) => {
                if !self.provider_writable(cx) {
                    return Ok(());
                }
                let added = self.prefs.extensions.add_skills(&paths)?;
                for path in paths {
                    self.extensions.status.insert(path, true);
                }
                self.extensions.discovered.clear();
                self.extensions.picked.clear();
                self.extensions.query = Default::default();
                if added > 0 {
                    self.save_provider_change(
                        format!(
                            "{}: {added}",
                            self.t("新增 Skill 引用", "Skill references added")
                        ),
                        cx,
                    );
                    return Ok(());
                }
                self.show(
                    format!(
                        "{}: {added}",
                        self.t("新增 Skill 引用", "Skill references added")
                    ),
                    cx,
                );
            }
            Update::Open(path) => {
                if self.prefs.extensions.skills.contains(&path) {
                    cx.open_with_system(&path);
                }
            }
            Update::Detail(path, text) => {
                if self.prefs.extensions.skills.contains(&path) {
                    if text.is_empty() {
                        self.extensions.status.remove(&path);
                    } else {
                        self.extensions.status.insert(path.clone(), true);
                    }
                    self.extensions.detail = Some((path, text));
                }
            }
        }
        Ok(())
    }

    fn extension_io(
        &mut self,
        cx: &mut Context<Self>,
        work: impl FnOnce() -> Result<Update, Issue> + Send + 'static,
    ) {
        if self.extensions.busy {
            return;
        }
        self.extensions.busy = true;
        self.extensions.searching = false;
        self.preedit.clear();
        let epoch = self.extensions.epoch;
        cx.notify();
        let task = cx.background_spawn(async move { work() });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                cx.notify();
                if (ui.page != Page::Settings
                    || ui.section != Section::Extensions
                    || ui.extensions.epoch != epoch)
                    && !matches!(result, Ok(Update::Exported))
                {
                    return;
                }
                if let Err(error) = result.and_then(|change| ui.extension_update(change, cx)) {
                    ui.extension_error(error, cx);
                }
            });
        })
        .detach();
    }

    fn pick_extension(&mut self, pick: Pick, cx: &mut Context<Self>) {
        if self.picking || self.extensions.busy {
            return;
        }
        self.picking = true;
        let epoch = self.extensions.epoch;
        let file = matches!(pick, Pick::Manifest);
        let prompt = match pick {
            Pick::Manifest => self.t(
                "选择不含密钥的 MCP JSON",
                "Select a non-sensitive MCP JSON file",
            ),
            Pick::Skill => self.t(
                "选择含 SKILL.md 的目录",
                "Select a folder containing SKILL.md",
            ),
            Pick::Collection => self.t(
                "选择集合目录，仅扫描直接子目录",
                "Select collection (immediate subfolders only)",
            ),
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: file,
            directories: !file,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.spawn(async move |this, cx| {
            let selected = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if ui.page != Page::Settings
                    || ui.section != Section::Extensions
                    || ui.extensions.epoch != epoch
                {
                    return;
                }
                let path = match selected {
                    Ok(Ok(Some(paths))) => {
                        let Some(path) = paths.into_iter().next() else {
                            return;
                        };
                        path
                    }
                    Ok(Ok(None)) => return,
                    _ => return ui.extension_error(Issue::Io, cx),
                };
                ui.extension_io(cx, move || match pick {
                    Pick::Manifest => {
                        let incoming = Manifest::read(&path)?;
                        Ok(Update::Preview(Preview::Import {
                            text: incoming.preview()?,
                            incoming,
                        }))
                    }
                    Pick::Collection => local::discover(&path).map(Update::Discovered),
                    Pick::Skill => {
                        if local::skill(&path) {
                            Ok(Update::Skills(vec![path]))
                        } else {
                            Err(Issue::Missing)
                        }
                    }
                });
            });
        })
        .detach();
        cx.notify();
    }

    fn export_mcp(&mut self, cx: &mut Context<Self>) {
        if self.picking || self.extensions.busy {
            return;
        }
        self.picking = true;
        let epoch = self.extensions.epoch;
        let rx = cx.prompt_for_new_path(Path::new(""), Some("CLI-Manager-MCP.json"));
        cx.spawn(async move |this, cx| {
            let selected = rx.await;
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if ui.page != Page::Settings
                    || ui.section != Section::Extensions
                    || ui.extensions.epoch != epoch
                {
                    return;
                }
                match selected {
                    Ok(Ok(Some(path))) => {
                        let mcp = ui.prefs.extensions.mcp.clone();
                        ui.extension_io(cx, move || {
                            mcp.export(&path)?;
                            Ok(Update::Exported)
                        });
                    }
                    Ok(Ok(None)) => {}
                    _ => ui.extension_error(Issue::Io, cx),
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn extension_empty(&self, title: &'static str, hint: &'static str, p: Theme) -> Div {
        col()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(4.))
            .p(px(15.))
            .min_h(px(80.))
            .bg(rgb(p.rail))
            .border_1()
            .border_dashed()
            .border_color(rgb(p.line))
            .rounded_lg()
            .child(text(title, 16., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(hint, 13., p.sub))
    }

    fn mcp_content(&self, p: Theme, cx: &Context<Self>) -> Div {
        if let Some(editor) = &self.extensions.editor {
            return self.mcp_form(editor, p, cx);
        }
        if let Some(preview) = &self.extensions.preview {
            return self.mcp_preview(preview, p, cx);
        }
        let servers = &self.prefs.extensions.mcp.servers;
        let empty = servers.is_empty();
        let header = row()
            .flex_none()
            .flex_wrap()
            .gap(px(8.))
            .child(
                text(self.t("MCP 服务", "MCP servers"), 16., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(div().flex_1())
            .child(self.save_mcp_button(p, cx))
            .child(
                p.button("preview-mcp", "")
                    .bg(rgb(p.active))
                    .child(icon(CODE, 14., p.text))
                    .child(self.t("配置预览", "Preview"))
                    .tooltip(p.tip(self.t(
                        "只读核对 CLI 配置或查看本地清单",
                        "Inspect CLI settings or the local manifest without writing",
                    )))
                    .on_click(cx.listener(|ui, _, _, cx| ui.inspect_target(Some(0), cx))),
            )
            .child(
                p.button("check-native", "")
                    .child(icon(REFRESH, 14., p.sub))
                    .child(self.t("刷新", "Refresh"))
                    .tooltip(p.tip(self.t(
                        "核对本机 CLI 中已托管的定义",
                        "Check managed entries in the native CLI files",
                    )))
                    .on_click(cx.listener(|ui, _, _, cx| ui.check_mcp_targets(cx))),
            )
            .child(
                p.button("export-mcp", self.t("导出清单", "Export JSON"))
                    .when(empty, |el| el.opacity(0.5).cursor_default())
                    .when(!empty, |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| ui.export_mcp(cx)))
                    }),
            )
            .child(
                p.button("add-mcp", "")
                    .child(icon(ADD, 14., p.sub))
                    .child(self.t("新增 MCP", "Add MCP"))
                    .tooltip(p.tip("Ctrl+N"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_mcp_editor(None, cx))),
            )
            .child(
                p.primary("import-mcp")
                    .h(px(32.))
                    .px(px(11.))
                    .text_size(px(13.))
                    .child(icon(FOLDER, 14., p.on_primary))
                    .child(self.t("导入 MCP", "Import MCP"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.pick_extension(Pick::Manifest, cx))),
            );
        let hint = self.t(
            "点击 Claude Code 或 Codex 图标选择服务，彩色表示已选。保存到 CLI 前会先预览，仅支持不含密钥的 stdio 命令。",
            "Choose Claude Code or Codex per row. Color means selected. Review before writing. Non-sensitive stdio commands only.",
        );
        let content = col()
            .gap(px(10.))
            .flex_none()
            .child(header)
            .child(text(hint, 12., p.sub))
            .child(self.mcp_pending(p, cx));
        if empty {
            return content.child(self.extension_empty(
                self.t("还没有 MCP 资源", "No MCP resources yet"),
                self.t(
                    "新增本地定义，或从非敏感 JSON 清单导入。",
                    "Add a local definition or import a non-sensitive JSON manifest.",
                ),
                p,
            ));
        }
        content.child(self.mcp_rows(p, cx))
    }

    fn import_manifest(&mut self, cx: &mut Context<Self>) {
        if !self.provider_writable(cx) {
            return;
        }
        let Some(Preview::Import { incoming, .. }) = self.extensions.preview.take() else {
            return;
        };
        self.extensions.query = Default::default();
        let names = incoming.servers.keys().cloned().collect::<Vec<_>>();
        match self.prefs.extensions.mcp.merge(incoming) {
            Ok(()) => {
                self.prefs.extensions.imported.extend(names);
                self.save_provider_change(
                    self.t("MCP 清单已导入", "MCP manifest imported").into(),
                    cx,
                );
            }
            Err(issue) => self.extension_error(issue, cx),
        }
        cx.notify();
    }

    fn mcp_preview(&self, preview: &Preview, p: Theme, cx: &Context<Self>) -> Div {
        let importing = matches!(preview, Preview::Import { .. });
        let title = if importing {
            self.t(
                "导入前请检查并确认不含密钥",
                "Check for credentials before importing",
            )
        } else {
            self.t("MCP 配置预览", "MCP configuration preview")
        };
        let panel = col()
            .flex_none()
            .gap(px(12.))
            .rounded_lg()
            .p(px(14.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.panel))
            .child(
                row()
                    .gap(px(8.))
                    .flex_wrap()
                    .child(text(title, 15., p.text).font_weight(FontWeight::SEMIBOLD))
                    .child(div().flex_1())
                    .child(p.button("close-preview", self.t("关闭", "Close")).on_click(
                        cx.listener(|ui, _, _, cx| {
                            ui.extensions.preview = None;
                            cx.notify();
                        }),
                    ))
                    .when(importing, |el| {
                        el.child(
                            p.primary("confirm-mcp")
                                .h(px(32.))
                                .text_size(px(13.))
                                .child(self.t("确认导入", "Confirm import"))
                                .on_click(cx.listener(|ui, _, _, cx| ui.import_manifest(cx))),
                        )
                    }),
            );
        panel.child(self.inspection_view(preview, p, cx))
    }

    fn skills_content(&self, p: Theme, cx: &Context<Self>) -> Div {
        let skills = &self.prefs.extensions.skills;
        let discovered = &self.extensions.discovered;
        let header = row()
            .flex_none()
            .flex_wrap()
            .gap(px(8.))
            .child(
                text(self.t("Skills 技能库", "Skill library"), 16., p.text)
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(div().flex_1())
            .child(
                p.button("refresh-skills", "")
                    .child(icon(REFRESH, 14., p.sub))
                    .child(self.t("刷新目录", "Refresh folders"))
                    .when(skills.is_empty(), |el| el.opacity(0.5).cursor_default())
                    .when(!skills.is_empty(), |el| {
                        el.on_click(cx.listener(|ui, _, _, cx| {
                            let paths = ui.prefs.extensions.skills.clone();
                            ui.extension_io(cx, move || {
                                let status = paths
                                    .into_iter()
                                    .map(|path| {
                                        let found = local::skill(&path);
                                        (path, found)
                                    })
                                    .collect();
                                Ok(Update::Refreshed(status))
                            });
                        }))
                    }),
            )
            .child(
                p.button("import-skill", "")
                    .child(icon(FOLDER, 14., p.sub))
                    .child(self.t("导入目录", "Import folder"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.pick_extension(Pick::Skill, cx))),
            )
            .child(
                p.primary("github-skills")
                    .h(px(32.))
                    .px(px(11.))
                    .text_size(px(13.))
                    .child(icon("Download", 15., p.on_primary))
                    .child(self.t("从 GitHub 安装", "Install from GitHub"))
                    .on_click(cx.listener(|ui, _, _, cx| ui.open_github_skills(cx))),
            );
        let mut content=col().flex_none().gap(px(12.)).child(header)
            .child(text(self.t(
                "点击 CLI 图标预览复制，展开查看来源和安装记录。记录不代表 CLI 已加载，移除引用不会删除文件。",
                "Select a CLI to review copying. Expand for origin and installation history. Records do not imply activation. Removing a reference keeps files."
            ),12.,p.sub))
            .child(row().gap(px(9.)).flex_wrap().p(px(10.)).bg(rgb(p.rail))
                .rounded_lg().border_1().border_color(rgb(p.line))
                .child(icon(FOLDER,16.,p.sub))
                .child(text(self.t("本地发现","Local discovery"),14.,p.text).font_weight(FontWeight::MEDIUM))
                .child(div().flex_1())
                .child(p.button("discover-skills",self.t("选择集合目录并扫描", "Select a collection to scan"))
                    .on_click(cx.listener(|ui,_,_,cx| ui.pick_extension(Pick::Collection,cx)))))
            .child(row().gap(px(8.)).child(p.badge(format!("{} {}",skills.len(),self.t("个技能","skills"))).text_color(rgb(p.accent)).rounded_full())
                .child(p.badge(format!("{} {}",self.prefs.extensions.records.counts(),self.t("条成功记录","successful copies"))).rounded_full()));
        if !discovered.is_empty() {
            content = content.child(self.discovered_skills(p, cx));
        }
        if skills.is_empty() {
            return content.child(self.extension_empty(
                self.t("还没有 Skill 引用", "No skill references yet"),
                self.t(
                    "可从 GitHub 安装或导入本地目录。",
                    "Install from GitHub or import a local folder.",
                ),
                p,
            ));
        }
        content.child(self.skill_rows(p, cx))
    }

    pub(crate) fn leave_settings_for(&mut self, section: Option<Section>, cx: &mut Context<Self>) {
        if self.can_leave_provider_editor(cx) {
            self.ask_leave(Destination::Settings(section), cx);
        }
    }

    fn ask_leave(&mut self, destination: Destination, cx: &mut Context<Self>) {
        if self.extensions.publishing() || self.extensions.leave.is_some() {
            return;
        }
        if self
            .extensions
            .editor
            .as_ref()
            .is_some_and(editor::McpEditor::dirty)
        {
            self.show(
                self.t(
                    "请先保存或取消编辑，再切换页面。",
                    "Save or cancel your edits before leaving.",
                ),
                cx,
            );
            return;
        }
        if self.page == Page::Settings
            && self.section == Section::Extensions
            && !self.extensions.skills
            && !self.extensions.delivery.open
            && self.has_mcp_changes()
        {
            if self.extensions.busy || self.picking {
                return;
            }
            self.preedit.clear();
            self.extensions.searching = false;
            self.extensions.native.review = None;
            self.extensions.leave = Some(destination);
            cx.notify();
        } else {
            self.finish_leave(destination, cx);
        }
    }

    fn finish_leave(&mut self, destination: Destination, cx: &mut Context<Self>) {
        match destination {
            Destination::Settings(None) => self.navigate(Page::Desk, cx),
            Destination::Settings(Some(section)) => {
                self.reset_input();
                self.section = section;
                self.refresh_settings_section(cx);
            }
            Destination::Library(_) | Destination::Project => {
                if self.extensions.busy || self.picking {
                    return;
                }
                self.preedit.clear();
                self.extensions.clear_drafts();
                self.resolve_extension_homes();
                self.extensions.delivery.close();
                if let Destination::Library(skills) = destination {
                    self.extensions.skills = skills
                } else {
                    self.show_deployment(cx);
                }
            }
        }
        cx.notify();
    }

    fn pending_leave(&self, p: Theme, cx: &Context<Self>) -> Div {
        let title = self.t("尚有 CLI 配置待保存", "Pending CLI changes");
        let hint = self.t(
            "选择已记在本地，尚未写入下列目标。可逐个核对写入，或留到下次处理。",
            "Selections are local only. Review each destination before leaving, or apply them later."
        );
        let actions = row()
            .gap(px(8.))
            .justify_end()
            .flex_wrap()
            .child(
                p.button("stay", self.t("留在此页", "Stay"))
                    .on_click(cx.listener(|ui, _, _, cx| {
                        ui.extensions.leave = None;
                        cx.notify();
                    })),
            )
            .child(
                p.button(
                    "leave-later",
                    self.t("稍后处理并离开", "Leave and apply later"),
                )
                .on_click(cx.listener(|ui, _, _, cx| {
                    if let Some(dest) = ui.extensions.leave.take() {
                        ui.finish_leave(dest, cx);
                    }
                })),
            );
        col()
            .flex_none()
            .gap(px(12.))
            .p(px(16.))
            .rounded_lg()
            .bg(rgb(p.panel))
            .border_1()
            .border_color(rgb(p.line))
            .child(text(title, 16., p.text).font_weight(FontWeight::SEMIBOLD))
            .child(text(hint, 13., p.sub))
            .child(self.mcp_pending(p, cx))
            .child(actions)
    }

    pub fn extensions_page(&self, p: Theme, width: f32, cx: &Context<Self>) -> Div {
        if let Some(dialog) = &self.extensions.github {
            return self.github_page(dialog, p, cx);
        }
        let skills = self.extensions.skills;
        let tabs = row()
            .flex_none()
            .gap(px(10.))
            .child(
                row()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .p(px(3.))
                    .rounded_lg()
                    .bg(rgb(p.rail))
                    .border_1()
                    .border_color(rgb(p.line))
                    .children([(false, "MCP", CODE), (true, "Skills", FOLDER)].map(
                        |(show_skills, label, symbol)| {
                            let selected = !self.extensions.delivery.open && show_skills == skills;
                            row()
                                .id(("extension-tab", show_skills as usize))
                                .h(px(30.))
                                .flex_1()
                                .justify_center()
                                .gap(px(6.))
                                .rounded_md()
                                .cursor_pointer()
                                .when(selected, |el| {
                                    el.bg(rgb(p.active))
                                        .shadow_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                })
                                .when(!selected, |el| el.hover(move |s| s.bg(rgb(p.hover))))
                                .child(icon(symbol, 15., if selected { p.accent } else { p.sub }))
                                .child(text(label, 13., if selected { p.accent } else { p.sub }))
                                .on_click(cx.listener(move |ui, _, _, cx| {
                                    if !selected {
                                        ui.ask_leave(Destination::Library(show_skills), cx);
                                    }
                                }))
                        },
                    )),
            )
            .child(
                p.button(
                    "extension-project-tab",
                    self.t("项目扩展", "Project extensions"),
                )
                .when(self.extensions.delivery.open, |el| {
                    el.bg(rgb(p.active)).text_color(rgb(p.accent))
                })
                .on_click(cx.listener(|ui, _, _, cx| {
                    if !ui.extensions.delivery.open {
                        ui.ask_leave(Destination::Project, cx);
                    }
                })),
            );
        let body = if self.extensions.busy || self.picking {
            text(
                self.t("正在处理本地清单…", "Working with local files…"),
                13.,
                p.sub,
            )
        } else if let Some(view) = &self.extensions.native.review {
            self.mcp_confirmation(view, p, cx)
        } else if self.extensions.leave.is_some() {
            self.pending_leave(p, cx)
        } else if let Some(item) = &self.extensions.removing {
            self.remove_prompt(item, p, cx)
        } else if self.extensions.delivery.open {
            self.project_extensions_page(p, cx)
        } else if skills {
            self.skills_content(p, cx)
        } else {
            self.mcp_content(p, cx)
        };
        let scroll_id =
            if self.extensions.leave.is_some() && self.extensions.native.review.is_none() {
                7
            } else if self.extensions.native.review.is_some() || self.extensions.preview.is_some() {
                6
            } else if self.extensions.removing.is_some() {
                5
            } else if self.extensions.delivery.open {
                3 + usize::from(self.extensions.delivery.review.is_some())
            } else if self.extensions.editor.is_some() {
                2
            } else {
                skills as usize
            };
        col().flex_1().min_h_0()
            .child(self.settings_heading(
                self.t("MCP 与 Skills","MCP & Skills"),
                self.t("管理本机 CLI 的 MCP 服务与 Skills。项目扩展单独配置。",
                    "Manage MCP servers and skills for local CLIs. Project extensions are separate."),
                p,cx).child(tabs))
            .child(col().id(("extension-page",scroll_id)).flex_1().min_h_0()
                .overflow_y_scroll()
                .when(scroll_id < 2, |el| el.track_scroll(&self.extensions.scroll)
                     .on_drag_move(cx.listener(Self::scroll_entry_drag)))
                .px(px(if width < 840. {14.} else {32.})).py(px(18.)).child(body))
    }
}
