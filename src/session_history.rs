//! 仅从显式选择的本地会话目录提取预览与统计。续聊交给对应 CLI，不保存或回放正文。
mod parse;
pub(crate) use parse::assistant_answers;
mod reader;
mod report;
mod resume;
mod usage;
pub(crate) use reader::same_directory;
pub(crate) use resume::{Resume, native_source, valid_id};
pub(crate) use usage::{FILE_LIMIT as USAGE_FILE_LIMIT, linked_usage};
pub(crate) use usage::{Report as DailyReport, today_tokens};
#[cfg(test)]
mod tests;
mod view;

use crate::{
    model::Tool,
    settings::Section,
    workspace::{Page, Workspace},
};
use gpui::{
    Context, Keystroke, PathPromptOptions, ScrollStrategy, UniformListScrollHandle, prelude::*,
};
pub use reader::Sources;
use std::{
    path::PathBuf,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub struct Sessions {
    project: Option<u64>,
    scoped: bool,
    linking: Option<u64>,
    index: reader::Index,
    selected: Option<u64>,
    review: Option<resume::Review>,
    reporting: bool,
    report: Option<usage::Report>,
    list_scroll: UniformListScrollHandle,
    content: Option<parse::Conversation>,
    error: Option<&'static str>,
    request: Option<Arc<()>>,
}

impl Sessions {
    pub fn blur(&mut self) {
        *self = Self::default();
    }
    // 只有当前页面持有强引用。离开、刷新或改选会话会取消旧读取，并阻止迟到的结果覆盖新内容。
    fn begin(&mut self) -> Weak<()> {
        self.error = None;
        let request = Arc::new(());
        let id = Arc::downgrade(&request);
        self.request = Some(request);
        id
    }
    fn finish(&mut self, id: &Weak<()>) -> bool {
        if id.strong_count() == 0 {
            return false;
        }
        self.request = None;
        true
    }
    fn selected(&self) -> Option<&reader::Entry> {
        let id = self.selected?;
        self.index.entries.iter().find(|entry| entry.id == id)
    }
}

impl Workspace {
    pub fn open_sessions(&mut self, project: Option<u64>, cx: &mut Context<Self>) {
        self.navigate(Page::Settings, cx);
        self.section = Section::Sessions;
        self.sessions.project = project.or(self.project_id());
        self.sessions.scoped = project.is_some();
        self.refresh_sessions(cx);
    }

    pub(crate) fn pick_agent_parent(&mut self, tab: u64, cx: &mut Context<Self>) {
        if let Some(project) = self.tab(tab).map(|t| t.project) {
            self.open_sessions(Some(project), cx);
            self.sessions.linking = Some(tab);
        }
    }

    fn refresh_sessions(&mut self, cx: &mut Context<Self>) {
        self.agents.clear_history();
        self.sessions.index = reader::Index::default();
        self.sessions.review = None;
        self.sessions.report = None;
        self.sessions.selected = None;
        self.sessions.content = None;
        self.sessions.request = None;
        self.sessions.error = None;
        self.sessions.list_scroll = UniformListScrollHandle::new();
        cx.notify();
        let sources = self.prefs.session_sources.clone();
        if sources.empty() {
            return;
        }
        let project = if self.sessions.scoped {
            let Some(project) = self.sessions.project.and_then(|id| self.prefs.project(id)) else {
                self.sessions.error = Some(self.t(
                    "项目已移除，请查看全部项目。",
                    "Project removed. Select all projects.",
                ));
                return;
            };
            Some(project.path.clone())
        } else {
            None
        };
        let request = self.sessions.begin();
        let current = request.clone();
        let scan = cx.background_spawn(async move {
            reader::scan(&sources, project.as_deref(), || current.strong_count() != 0)
        });
        cx.spawn(async move |this, cx| {
            let index = scan.await;
            let _ = this.update(cx, |ui, cx| {
                if ui.sessions.finish(&request) {
                    ui.sessions.index = index;
                    if ui.sessions.reporting {
                        ui.calculate_usage(cx);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn choose_history_source(&mut self, tool: Tool, cx: &mut Context<Self>) {
        if self.picking || self.sessions.request.is_some() {
            return;
        }
        let prompt = if tool == Tool::Codex {
            self.t(
                "选择自己的 Codex sessions 目录",
                "Select your Codex sessions folder",
            )
        } else {
            self.t(
                "选择自己的 Claude projects 目录",
                "Select your Claude projects folder",
            )
        };
        self.picking = true;
        let request = self.sessions.begin();
        let selected = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(prompt.into()),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = selected.await;
            let path = match result {
                Ok(Ok(Some(paths))) => paths.into_iter().next().ok_or(()).map(Some),
                Ok(Ok(None)) => Ok(None),
                _ => Err(()),
            };
            let path = if let Ok(Some(dir)) = path {
                cx.background_spawn(async move {
                    reader::directory(&dir).then_some(Some(dir)).ok_or(())
                })
                .await
            } else {
                path
            };
            let _ = this.update(cx, |ui, cx| {
                ui.picking = false;
                cx.notify();
                if !ui.sessions.finish(&request) {
                    return;
                }
                match path {
                    Ok(Some(dir))=>ui.set_history_source(tool,Some(dir),cx),
                    Ok(None)=>{},
                    Err(())=>ui.show(ui.t(
                        "请选择可访问的本地目录，不支持链接、网络路径或驱动器根目录。",
                        "Choose a readable local folder, not a link, network path or drive root.",
                    ),cx),
                }
            });
        })
        .detach();
    }

    fn set_history_source(&mut self, tool: Tool, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.agents.forget_source(tool);
        self.prefs.session_sources.set(tool, path);
        self.save();
        self.refresh_sessions(cx);
    }

    fn preview_session(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(position) = self
            .sessions
            .index
            .entries
            .iter()
            .position(|entry| entry.id == id)
        else {
            return;
        };
        self.agents.clear_history();
        self.sessions.review = None;
        let item = self.sessions.index.entries[position].clone();
        self.sessions
            .list_scroll
            .scroll_to_item(position, ScrollStrategy::Nearest);
        self.sessions.selected = Some(id);
        self.sessions.content = None;
        let request = self.sessions.begin();
        let current = request.clone();
        cx.notify();
        let read =
            cx.background_spawn(
                async move { reader::preview(&item, || current.strong_count() != 0) },
            );
        cx.spawn(async move |this, cx| {
            let result = read.await;
            let _ = this.update(cx, |ui, cx| {
                if !ui.sessions.finish(&request) {
                    return;
                }
                match result {
                    Ok(data) => ui.sessions.content = Some(data),
                    Err(_) => {
                        ui.sessions.error = Some(ui.t(
                            "记录已变化或不可访问，请刷新。",
                            "Record changed or unavailable. Refresh to retry.",
                        ))
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn sessions_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) -> bool {
        if self.page != Page::Settings || self.section != Section::Sessions || self.picking {
            return false;
        }
        if self.agents.history_open() && self.agent_history_key(&key.key, cx) {
            return true;
        }
        if self.sessions.review.is_some() {
            if key.key == "escape" {
                self.sessions.review = None;
                cx.notify();
            }
            return true;
        }
        if self.sessions.reporting && key.key == "escape" {
            self.show_session_usage(false, cx);
            return true;
        }
        let entries = &self.sessions.index.entries;
        match key.key.as_str() {
            "f5" => self.refresh_sessions(cx),
            "enter" if !self.sessions.reporting && self.sessions.content.is_some() => {
                if let Some(id) = self.sessions.linking {
                    if let Some(source) = self
                        .sessions
                        .selected()
                        .and_then(reader::Entry::agent_source)
                    {
                        self.link_agent_history(id, source, cx);
                    }
                } else {
                    self.review_resume(cx)
                }
            }
            "up" | "down" if !self.sessions.reporting && !entries.is_empty() => {
                let selected = entries
                    .iter()
                    .position(|e| Some(e.id) == self.sessions.selected);
                let index = match selected {
                    None => 0,
                    Some(n) if key.key == "up" => n.saturating_sub(1),
                    Some(n) => (n + 1).min(entries.len() - 1),
                };
                if Some(index) != selected {
                    self.preview_session(entries[index].id, cx);
                }
            }
            _ => return false,
        }
        true
    }
}
