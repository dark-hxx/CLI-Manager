//! GitHub 安装分三步：只读目录树 → 比对选中包内容 → 确认本地发布。
mod install;
mod repository;
#[cfg(test)]
mod tests;
mod view;

use super::{Library, Workspace, deploy, local};
use crate::{
    find::Line,
    model::{Language, Tool, cli_home},
};
use gpui::{AppContext, Context, Keystroke};
use install::{Plan, Report};
use repository::{Preview, Repository};
use std::{collections::BTreeSet, path::PathBuf, sync::Arc};

const TARGETS: [Option<Tool>; 3] = [None, Some(Tool::Claude), Some(Tool::Codex)];

#[derive(Default)]
enum Step {
    #[default]
    Source,
    Pick(Arc<Preview>),
    Local,
    Review(Option<Arc<Preview>>, Arc<Plan>),
    Done(Report),
}

#[derive(Default)]
pub(super) struct Dialog {
    fields: [Line; 3],
    focus: Option<usize>,
    step: Step,
    selected: BTreeSet<usize>,
    target: Option<(Tool, PathBuf)>,
    local: Option<PathBuf>,
    dropdown: Option<usize>,
    expanded: usize,
    files: bool,
    error: Option<String>,
    pending: Option<Arc<()>>,
    publishing: bool,
}

impl Dialog {
    pub fn publishing(&self) -> bool {
        self.publishing
    }

    fn toggle_target(&mut self) {
        if self.dropdown.take().is_none() {
            self.dropdown = TARGETS
                .iter()
                .position(|target| *target == self.target.as_ref().map(|(tool, _)| *tool));
        }
    }

    fn focus(&mut self, n: usize) {
        self.focus = Some(n);
        self.fields[n].all = !self.fields[n].query.is_empty();
    }

    pub fn insert(&mut self, input: &str, lang: Language) {
        if let Some(idx) = self.focus
            && self.pending.is_none()
            && matches!(self.step, Step::Source)
        {
            let field = &mut self.fields[idx];
            let len = if field.all { 0 } else { field.query.len() };
            let input = input.trim_end_matches(['\r', '\n']);
            if len.saturating_add(input.len()) > 2048 || input.chars().any(char::is_control) {
                self.error = Some(
                    lang.t(
                        "只接受单行文本，最多 2048 字节",
                        "Use a single line, at most 2048 bytes",
                    )
                    .into(),
                );
                return;
            }
            field.insert(input, 2048);
            self.error = None;
        }
    }

    fn back(&mut self) -> bool {
        if self.publishing {
            return false;
        }
        self.error = None;
        if self.local.is_some() {
            return true;
        }
        if self.pending.take().is_some() {
            if matches!(self.step, Step::Source) {
                self.focus(0);
            }
            return false;
        }
        if self.dropdown.take().is_some() {
            return false;
        }
        match &self.step {
            Step::Pick(_) => {
                self.step = Step::Source;
                self.target = None;
                self.focus(0);
            }
            Step::Review(Some(preview), _) => self.step = Step::Pick(preview.clone()),
            Step::Review(None, _) | Step::Done(_) | Step::Source | Step::Local => return true,
        }
        false
    }
}

impl Workspace {
    pub(super) fn review_skill_copy(&mut self, path: PathBuf, cli: Tool, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking || !self.prefs.extensions.skills.contains(&path) {
            return;
        }
        let Some(home) = cli_home::config_dir(cli, self.prefs.session_sources.home(cli)) else {
            self.show(
                self.t(
                    "请先在供应商中选择 CLI Home",
                    "Choose a CLI Home in Providers first",
                ),
                cx,
            );
            return;
        };
        self.preedit.clear();
        self.extensions.searching = false;
        self.extensions.github = Some(Dialog {
            step: Step::Local,
            local: Some(path),
            target: Some((cli, home)),
            ..Default::default()
        });
        self.github_next(cx);
    }

    pub(super) fn open_github_skills(&mut self, cx: &mut Context<Self>) {
        if self.extensions.busy || self.picking {
            return;
        }
        self.extensions.clear_drafts();
        self.preedit.clear();
        self.extensions.github = Some(Dialog {
            focus: Some(0),
            ..Default::default()
        });
        cx.notify();
    }

    fn github_back(&mut self, close: bool, cx: &mut Context<Self>) {
        let Some(dialog) = self.extensions.github.as_mut() else {
            return;
        };
        if dialog.publishing {
            return;
        }
        self.preedit.clear();
        self.cursor = None;
        if close || dialog.back() {
            self.extensions.github = None;
        }
        cx.notify();
    }

    pub(super) fn github_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        let Some(dialog) = self.extensions.github.as_mut() else {
            return false;
        };
        let name = key.key.as_str();
        let ctrl = key.modifiers.control;
        if name == "escape" {
            self.github_back(false, cx);
            return true;
        }
        if dialog.pending.is_some() || dialog.publishing {
            return true;
        }
        if let Step::Pick(preview) = &dialog.step {
            if let Some(n) = dialog.dropdown {
                match name {
                    "up" => dialog.dropdown = Some((n + TARGETS.len() - 1) % TARGETS.len()),
                    "down" => dialog.dropdown = Some((n + 1) % TARGETS.len()),
                    "enter" | "space" => self.github_target(TARGETS[n], cx),
                    "tab" | "f4" => dialog.dropdown = None,
                    _ => {}
                }
                cx.notify();
                return true;
            }
            if name == "f4" {
                dialog.toggle_target();
            } else if ctrl && name == "a" {
                dialog.selected = preview
                    .packages
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| (!p.blocked).then_some(i))
                    .collect();
                dialog.error = None;
            } else if name == "enter" {
                self.github_next(cx);
            }
            cx.notify();
            return true;
        }
        if !matches!(dialog.step, Step::Source) {
            if name == "enter" && !matches!(dialog.step, Step::Review(..)) {
                self.github_next(cx);
            }
            return true;
        }
        let n = dialog.focus.unwrap_or(0);
        match name {
            "tab" => {
                self.preedit.clear();
                dialog.focus((n + if key.modifiers.shift { 2 } else { 1 }) % 3);
            }
            "enter" => self.github_next(cx),
            "a" if ctrl => dialog.fields[n].all = true,
            "v" if ctrl => self.paste(cx),
            "c" if ctrl && dialog.fields[n].all => cx.write_to_clipboard(
                gpui::ClipboardItem::new_string(dialog.fields[n].query.clone()),
            ),
            "left" | "right" | "home" | "end" | "backspace" | "delete" => {
                dialog.fields[n].edit(name);
                dialog.error = None;
            }
            _ => return ctrl,
        }
        cx.notify();
        true
    }

    fn github_target(&mut self, tool: Option<Tool>, cx: &mut Context<Self>) {
        let target = tool.and_then(|t| {
            cli_home::config_dir(t, self.prefs.session_sources.home(t)).map(|p| (t, p))
        });
        let lang = self.lang();
        if let Some(d) = self.extensions.github.as_mut() {
            if d.pending.is_some() {
                return;
            }
            d.dropdown = None;
            if tool.is_some() && target.is_none() {
                d.error = Some(
                    lang.t(
                        "无法确定 CLI Home，请先在供应商设置中选择目录",
                        "Choose a CLI Home in Providers first",
                    )
                    .into(),
                );
            } else {
                d.target = target;
                d.error = None;
            }
        }
        cx.notify();
    }

    fn github_next(&mut self, cx: &mut Context<Self>) {
        let lang = self.lang();
        let Some(dialog) = self.extensions.github.as_mut() else {
            return;
        };
        if dialog.pending.is_some() || dialog.publishing || !self.preedit.is_empty() {
            return;
        }
        dialog.dropdown = None;
        dialog.error = None;
        cx.notify();
        match &dialog.step {
            Step::Source => {
                let Some(repo) =
                    Repository::parse(dialog.fields.each_ref().map(|f| f.query.as_str()))
                else {
                    dialog.error = Some(
                        lang.t(
                            "请检查 GitHub 公共仓库地址、引用和相对子目录",
                            "Check the GitHub URL, ref and relative folder",
                        )
                        .into(),
                    );
                    return;
                };
                self.github_fetch(cx, move |current| {
                    repo.discover(lang, current)
                        .map(|r| Step::Pick(Arc::new(r)))
                });
            }
            Step::Pick(preview) => {
                if let Err(e) = preview.selection(&dialog.selected, lang) {
                    dialog.error = Some(e);
                    return;
                }
                let preview = preview.clone();
                let target = dialog.target.clone();
                let selected = dialog.selected.clone();
                let library = self.prefs.extensions.clone();
                self.github_fetch(cx, move |current| {
                    let packages = preview.download(&selected, lang, current)?;
                    let path = crate::model::config_file()
                        .map_err(|_| lang.t("无法定位工作区", "Cannot locate workspace"))?;
                    let root = path
                        .parent()
                        .ok_or_else(|| lang.t("工作区路径无效", "Invalid workspace path"))?;
                    let plan = Plan::new(root, &preview, packages, target, &library, lang)?;
                    Ok(Step::Review(Some(preview), Arc::new(plan)))
                });
            }
            Step::Local => {
                let (Some(path), Some((cli, home))) = (dialog.local.clone(), dialog.target.clone())
                else {
                    return;
                };
                self.github_fetch(cx, move |_| {
                    let plan =
                        Plan::local(&path, cli, home).map_err(|e| install::failure(e, lang))?;
                    Ok(Step::Review(None, Arc::new(plan)))
                });
            }
            Step::Review(_, plan) => {
                if plan.target.as_ref().is_some_and(|(tool, home)| {
                    cli_home::config_dir(*tool, self.prefs.session_sources.home(*tool)).as_ref()
                        != Some(home)
                }) || dialog
                    .local
                    .as_ref()
                    .is_some_and(|path| !self.prefs.extensions.skills.contains(path))
                {
                    dialog.error = Some(
                        lang.t(
                            "目标 Home 或引用已变化，请关闭并重新选择",
                            "CLI Home or reference changed. Close and select again.",
                        )
                        .into(),
                    );
                    return;
                }
                let plan = plan.clone();
                if !self.provider_writable(cx) {
                    return;
                }
                self.publish_skills(plan, cx);
            }
            Step::Done(_) => self.github_back(true, cx),
        }
    }

    fn github_fetch(
        &mut self,
        cx: &mut Context<Self>,
        job: impl FnOnce(&(dyn Fn() -> bool + Sync)) -> Result<Step, String> + Send + 'static,
    ) {
        let Some(dialog) = &mut self.extensions.github else {
            return;
        };
        let owner = Arc::new(());
        let request = Arc::downgrade(&owner);
        dialog.pending = Some(owner);
        dialog.focus = None;
        self.cursor = None;
        let current = request.clone();
        let work = cx.background_spawn(async move { job(&|| current.strong_count() > 0) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |ui, cx| {
                if request.strong_count() == 0 {
                    return;
                }
                let Some(dialog) = &mut ui.extensions.github else {
                    return;
                };
                dialog.pending = None;
                match result {
                    Err(e) => {
                        if matches!(dialog.step, Step::Source) {
                            dialog.focus(0);
                        }
                        dialog.error = Some(e);
                    }
                    Ok(step) => {
                        if let Step::Pick(ref preview) = step {
                            dialog.selected = preview
                                .packages
                                .iter()
                                .enumerate()
                                .filter_map(|(i, p)| (!p.blocked).then_some(i))
                                .collect();
                        }
                        dialog.files = false;
                        dialog.expanded = 0;
                        dialog.step = step;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn publish_skills(&mut self, plan: Arc<Plan>, cx: &mut Context<Self>) {
        let lang = self.lang();
        let Some(d) = &mut self.extensions.github else {
            return;
        };
        d.publishing = true;
        self.extensions.busy = true;
        let work = cx.background_spawn(async move { plan.publish(lang) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |ui, cx| {
                ui.extensions.busy = false;
                let changed = result.save(&mut ui.prefs.extensions);
                for path in &result.paths {
                    ui.extensions.status.insert(path.clone(), true);
                }
                if let Some(dialog) = ui.extensions.github.as_mut() {
                    dialog.publishing = false;
                    dialog.step = Step::Done(result);
                }
                match changed {
                    Err(_) => ui.show(
                        lang.t(
                            "文件已发布，但本地清单已变化，请手动导入目录",
                            "Files published, but library changed. Import the folders manually.",
                        ),
                        cx,
                    ),
                    Ok(true) => ui.save_provider_change(
                        lang.t(
                            "已保存 Skill 来源与操作记录",
                            "Skill source and results recorded",
                        )
                        .into(),
                        cx,
                    ),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
